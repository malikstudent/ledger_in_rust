use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::sync::{Mutex, MutexGuard};

// Tes dalam satu file berbagi database yang sama, jadi harus berjalan satu per satu.
pub static DB_LOCK: Mutex<()> = Mutex::new(());

/// Membuka pool baru dan mengosongkan tabel. Mengembalikan url juga,
/// supaya tes bisa membuka pool kedua seolah-olah node lain.
pub async fn pool_bersih(max_conn: u32) -> (MutexGuard<'static, ()>, PgPool, String) {
    let guard = DB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL harus diset");
    let pool = PgPoolOptions::new()
        .max_connections(max_conn)
        .connect(&url)
        .await
        .expect("koneksi database gagal");

    sqlx::migrate!("./migrations").run(&pool).await.expect("migrasi gagal");
    sqlx::query("TRUNCATE accounts, executed_txs").execute(&pool).await.expect("truncate gagal");
    sqlx::query("UPDATE minted SET total = 0 WHERE id = 1")
        .execute(&pool)
        .await
        .expect("reset minted gagal");

    (guard, pool, url)
}
