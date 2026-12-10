use ledger_in_rust::ledger::Ledger;
use sqlx::postgres::PgPoolOptions;

async fn setup() -> Ledger {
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

    Ledger::new(pool)
}

#[tokio::test]
async fn invarian_terjaga_setelah_transfer() {
    let ledger = setup().await;

    ledger.create_account("malik", 100).await.unwrap();
    ledger.create_account("kilam", 0).await.unwrap();
    ledger.execute_transfer("malik", "kilam", 30).await.unwrap();

    let (total_balance, total_minted) = ledger.check_invariant().await.unwrap();
    assert_eq!(total_balance, 100);
    assert_eq!(total_minted, 100);
}
