mod common;

use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::{config_fingerprint, Node, SCHEMA_VERSION};
use std::sync::Arc;
use tokio::net::TcpListener;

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
    let err = Node::load("rs1", Ledger::new(pool), 2, auth)
        .await
        .err()
        .expect("node harus menolak start");
    assert!(
        err.to_string().contains("lebih baru"),
        "alasan harus menyebut skema lebih baru, dapat: {err}"
    );
}

#[tokio::test]
async fn load_mengisi_versi_skema_jika_kosong() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let auth = Authority::new(vec!["rs1".into()]);
    Node::load("rs1", Ledger::new(pool.clone()), 2, auth)
        .await
        .unwrap();
    let v: (i64,) = sqlx::query_as("SELECT version FROM schema_info WHERE id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(v.0, SCHEMA_VERSION as i64);
}

#[tokio::test]
async fn handshake_jaringan_menolak_fingerprint_peer_yang_berbeda() {
    let _guard = common::lock_db();
    let pool_a = common::pool_db("ledger_test_rs_n1", 5).await;
    let pool_b = common::pool_db("ledger_test_rs_n2", 5).await;
    let validators_a = Authority::new(vec!["rs1".into(), "rs2".into()]);
    let validators_b = Authority::new(vec!["rs1".into(), "rs3".into()]);
    let a = Arc::new(Node::with_config(
        "rs1",
        Ledger::new(pool_a),
        2,
        validators_a,
    ));
    let b = Arc::new(Node::with_config(
        "rs2",
        Ledger::new(pool_b),
        2,
        validators_b,
    ));
    let listen_a = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let listen_b = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_a = listen_a.local_addr().unwrap().to_string();
    let addr_b = listen_b.local_addr().unwrap().to_string();
    a.clone().run(listen_a, vec![addr_b]).await;
    b.clone().run(listen_b, vec![addr_a]).await;

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(a.peer_ids().is_empty());
    assert!(b.peer_ids().is_empty());
}
