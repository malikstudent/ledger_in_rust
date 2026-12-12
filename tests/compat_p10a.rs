mod common;

use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::{config_fingerprint, Node, SCHEMA_VERSION};

#[test]
fn fingerprint_berbeda_jika_validator_berbeda() {
    let a = Authority::new(vec!["rs1".into(), "rs2".into()]);
    let b = Authority::new(vec!["rs1".into(), "rs3".into()]);
    assert_ne!(config_fingerprint(2, &a), config_fingerprint(2, &b));
}

#[test]
fn fingerprint_berbeda_jika_block_size_berbeda() {
    let a = Authority::new(vec!["rs1".into()]);
    assert_ne!(config_fingerprint(2, &a), config_fingerprint(3, &a));
}

#[test]
fn fingerprint_stabil_untuk_konfigurasi_sama() {
    let a = Authority::new(vec!["rs1".into(), "rs2".into()]);
    assert_eq!(config_fingerprint(2, &a), config_fingerprint(2, &a));
}

#[tokio::test]
async fn load_menolak_skema_lebih_baru_dari_binary() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    sqlx::query("UPDATE schema_info SET version = $1 WHERE id = 1")
        .bind(SCHEMA_VERSION as i64 + 1)
        .execute(&pool)
        .await
        .unwrap();
    let auth = Authority::new(vec!["rs1".into()]);
    let err = Node::load("rs1", Ledger::new(pool), 2, auth).await.err().expect("node harus menolak start");
    assert!(err.to_string().contains("lebih baru"), "alasan harus menyebut skema lebih baru, dapat: {err}");
}

#[tokio::test]
async fn load_mengisi_versi_skema_jika_kosong() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let auth = Authority::new(vec!["rs1".into()]);
    Node::load("rs1", Ledger::new(pool.clone()), 2, auth).await.unwrap();
    let v: (i64,) = sqlx::query_as("SELECT version FROM schema_info WHERE id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(v.0, SCHEMA_VERSION as i64);
}
