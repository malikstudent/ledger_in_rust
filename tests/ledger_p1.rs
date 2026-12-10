use ledger_in_rust::ledger::Ledger;
use sqlx::postgres::PgPoolOptions;
use std::sync::{Mutex, MutexGuard};

// Semua tes memakai database yang sama, jadi harus berjalan satu per satu.
static DB_LOCK: Mutex<()> = Mutex::new(());

async fn setup() -> (MutexGuard<'static, ()>, Ledger) {
    let guard = DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL harus diset");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("koneksi database gagal");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrasi gagal");
    sqlx::query("TRUNCATE accounts")
        .execute(&pool)
        .await
        .expect("truncate gagal");
    sqlx::query("UPDATE minted SET total = 0 WHERE id = 1")
        .execute(&pool)
        .await
        .expect("reset minted gagal");

    (guard, Ledger::new(pool))
}

async fn assert_invarian(ledger: &Ledger, total_saldo: i64, total_minted: i64) {
    let (saldo, minted) = ledger.check_invariant().await.unwrap();
    assert_eq!(saldo, total_saldo, "total saldo tidak sesuai");
    assert_eq!(minted, total_minted, "total minted tidak sesuai");
}

#[tokio::test]
async fn saldo_awal_dan_invarian_awal() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();
    l.create_account("kilam", 0).await.unwrap();

    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    assert_eq!(l.get_balance("kilam").await.unwrap(), Some(0));
    assert_invarian(&l, 100, 100).await;
}

#[tokio::test]
async fn transfer_mengubah_saldo_kedua_akun() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();
    l.create_account("kilam", 0).await.unwrap();

    l.execute_transfer("malik", "kilam", 30).await.unwrap();

    assert_eq!(l.get_balance("malik").await.unwrap(), Some(70));
    assert_eq!(l.get_balance("kilam").await.unwrap(), Some(30));
    assert_invarian(&l, 100, 100).await;
}

#[tokio::test]
async fn konservasi_setelah_beberapa_transfer() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();
    l.create_account("kilam", 0).await.unwrap();
    l.create_account("alice", 50).await.unwrap();

    l.execute_transfer("malik", "kilam", 40).await.unwrap();
    l.execute_transfer("kilam", "alice", 10).await.unwrap();
    l.execute_transfer("alice", "malik", 25).await.unwrap();

    assert_invarian(&l, 150, 150).await;
}

#[tokio::test]
async fn overdraft_ditolak_tanpa_perubahan() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();
    l.create_account("kilam", 0).await.unwrap();

    let hasil = l.execute_transfer("malik", "kilam", 150).await;

    assert!(hasil.is_err(), "overdraft seharusnya ditolak");
    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    assert_eq!(l.get_balance("kilam").await.unwrap(), Some(0));
    assert_invarian(&l, 100, 100).await;
}

#[tokio::test]
async fn nominal_nol_dan_negatif_ditolak() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();
    l.create_account("kilam", 0).await.unwrap();

    assert!(l.execute_transfer("malik", "kilam", 0).await.is_err());
    assert!(l.execute_transfer("malik", "kilam", -5).await.is_err());

    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    assert_invarian(&l, 100, 100).await;
}

#[tokio::test]
async fn genesis_saldo_negatif_ditolak() {
    let (_g, l) = setup().await;

    assert!(l.create_account("malik", -1).await.is_err());

    assert_eq!(l.get_balance("malik").await.unwrap(), None);
    assert_invarian(&l, 0, 0).await;
}

#[tokio::test]
async fn transfer_ke_diri_sendiri_ditolak() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();

    assert!(l.execute_transfer("malik", "malik", 10).await.is_err());

    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    assert_invarian(&l, 100, 100).await;
}

#[tokio::test]
async fn akun_tidak_ditemukan_ditolak_tanpa_perubahan() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();

    // Penerima "ghost" tidak ada. Saldo pengirim tidak boleh berkurang.
    assert!(l.execute_transfer("malik", "ghost", 10).await.is_err());

    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    assert_eq!(l.get_balance("ghost").await.unwrap(), None);
    assert_invarian(&l, 100, 100).await;
}

#[tokio::test]
async fn akun_duplikat_ditolak() {
    let (_g, l) = setup().await;
    l.create_account("malik", 100).await.unwrap();

    assert!(l.create_account("malik", 500).await.is_err());

    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    assert_invarian(&l, 100, 100).await;
}
