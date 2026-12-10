#![allow(dead_code)]

use std::sync::{Mutex, MutexGuard};

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

// Tes dalam satu file berbagi database, jadi harus berjalan satu per satu.
pub static DB_LOCK: Mutex<()> = Mutex::new(());

/// Kunci global. Dipakai tes yang memakai beberapa database sekaligus.
pub fn lock_db() -> MutexGuard<'static, ()> {
    DB_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Membuka pool ke database `ledger_test_rs` yang sudah bersih.
pub async fn pool_bersih(max_conn: u32) -> (MutexGuard<'static, ()>, PgPool, String) {
    let guard = lock_db();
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

/// Pool ke database `nama` di server yang sama dengan TEST_DATABASE_URL, sudah bersih.
/// Database harus dibuat dulu dengan CREATE DATABASE.
pub async fn pool_db(nama: &str, max_conn: u32) -> PgPool {
    let base = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL harus diset");
    let (prefix, _) = base.rsplit_once('/').expect("format TEST_DATABASE_URL tidak valid");
    let url = format!("{prefix}/{nama}");
    let pool = PgPoolOptions::new()
        .max_connections(max_conn)
        .connect(&url)
        .await
        .expect("koneksi database node gagal");

    sqlx::migrate!("./migrations").run(&pool).await.expect("migrasi gagal");
    sqlx::query("TRUNCATE accounts, executed_txs").execute(&pool).await.expect("truncate gagal");
    sqlx::query("UPDATE minted SET total = 0 WHERE id = 1")
        .execute(&pool)
        .await
        .expect("reset minted gagal");
    pool
}
