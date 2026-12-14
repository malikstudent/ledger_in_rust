#![allow(dead_code)]

use std::sync::{Mutex, MutexGuard};

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

pub static DB_LOCK: Mutex<()> = Mutex::new(());

pub fn lock_db() -> MutexGuard<'static, ()> {
    DB_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

async fn kosongkan(pool: &PgPool) {
    sqlx::migrate!("./migrations")
        .run(pool)
        .await
        .expect("migrasi gagal");
    sqlx::query("TRUNCATE profiles, accounts, executed_txs, blocks, mempool, pending")
        .execute(pool)
        .await
        .expect("truncate gagal");
    sqlx::query("UPDATE minted SET total = 0 WHERE id = 1")
        .execute(pool)
        .await
        .expect("reset minted gagal");
    sqlx::query("UPDATE schema_info SET version = 7 WHERE id = 1")
        .execute(pool)
        .await
        .expect("reset schema_info gagal");
}

pub async fn pool_bersih(max_conn: u32) -> (MutexGuard<'static, ()>, PgPool, String) {
    let guard = lock_db();
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL harus diset");
    let pool = PgPoolOptions::new()
        .max_connections(max_conn)
        .connect(&url)
        .await
        .expect("koneksi database gagal");
    kosongkan(&pool).await;
    (guard, pool, url)
}

pub async fn pool_db(nama: &str, max_conn: u32) -> PgPool {
    let base = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL harus diset");
    let (prefix, _) = base
        .rsplit_once('/')
        .expect("format TEST_DATABASE_URL tidak valid");
    let url = format!("{prefix}/{nama}");
    let pool = PgPoolOptions::new()
        .max_connections(max_conn)
        .connect(&url)
        .await
        .expect("koneksi database node gagal");
    kosongkan(&pool).await;
    pool
}
