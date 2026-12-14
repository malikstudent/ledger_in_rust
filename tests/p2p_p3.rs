mod common;

use std::sync::{Arc, MutexGuard};
use std::time::Duration;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::SignedTx;
use sqlx::PgPool;
use tokio::net::TcpListener;

const RECEIVER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn priv_hex() -> String {
    "01".repeat(32)
}

fn tx(nonce: u64) -> SignedTx {
    create_signed_tx("ed25519", &priv_hex(), RECEIVER, 5, nonce).unwrap()
}

fn pengirim() -> String {
    tx(1).sender
}

/// Database bersih berisi pengirim (saldo 1000) dan penerima. Semua node memakai pool yang sama.
async fn siapkan() -> (MutexGuard<'static, ()>, PgPool) {
    let (guard, pool, _) = common::pool_bersih(10).await;
    let l = Ledger::new(pool.clone());
    l.create_account(&pengirim(), 1000).await.unwrap();
    l.create_account(RECEIVER, 0).await.unwrap();
    (guard, pool)
}

async fn node(id: &str, pool: &PgPool) -> (Arc<Node>, TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    (
        Arc::new(Node::with_config(
            id,
            Ledger::new(pool.clone()),
            5,
            Authority::new(vec!["node1".into(), "node2".into(), "node3".into()]),
        )),
        listener,
        addr,
    )
}

/// Menunggu kondisi terpenuhi, sampai 10 detik. Dipakai karena gossip berjalan asinkron.
async fn wait_until(cond: impl Fn() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timeout: kondisi tidak tercapai dalam 10 detik");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gossip_menyebarkan_tx_ke_peer() {
    let (_g, pool) = siapkan().await;
    let (a, la, addr_a) = node("node1", &pool).await;
    let (b, lb, addr_b) = node("node2", &pool).await;
    a.clone()
        .run_without_auto_processing_for_test(la, vec![addr_b])
        .await;
    b.clone()
        .run_without_auto_processing_for_test(lb, vec![addr_a])
        .await;

    wait_until(|| a.peer_ids().len() == 1 && b.peer_ids().len() == 1).await;

    a.submit(tx(1)).await.unwrap();
    wait_until(|| b.mempool_len() == 1).await;
    assert_eq!(a.mempool_len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn topologi_a_b_c_tanpa_loop() {
    let (_g, pool) = siapkan().await;
    let (n1, l1, a1) = node("node1", &pool).await;
    let (n2, l2, a2) = node("node2", &pool).await;
    let (n3, l3, a3) = node("node3", &pool).await;

    // Rantai: node1 - node2 - node3. node1 dan node3 tidak terhubung langsung.
    n1.clone()
        .run_without_auto_processing_for_test(l1, vec![a2.clone()])
        .await;
    n2.clone()
        .run_without_auto_processing_for_test(l2, vec![a1.clone(), a3.clone()])
        .await;
    n3.clone()
        .run_without_auto_processing_for_test(l3, vec![a2.clone()])
        .await;

    wait_until(|| n1.peer_ids().len() == 1 && n2.peer_ids().len() == 2 && n3.peer_ids().len() == 1)
        .await;

    n1.submit(tx(1)).await.unwrap();
    wait_until(|| n3.mempool_len() == 1).await;

    // Beri waktu untuk kemungkinan loop. Setiap node tetap hanya punya satu salinan.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(n1.mempool_len(), 1);
    assert_eq!(n2.mempool_len(), 1);
    assert_eq!(n3.mempool_len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn node_yang_bergabung_menerima_mempool_lewat_sync() {
    let (_g, pool) = siapkan().await;
    let (n1, l1, a1) = node("node1", &pool).await;
    n1.submit(tx(1)).await.unwrap(); // transaksi masuk sebelum ada peer
    n1.clone()
        .run_without_auto_processing_for_test(l1, vec![])
        .await;

    let (n2, l2, _a2) = node("node2", &pool).await;
    n2.clone()
        .run_without_auto_processing_for_test(l2, vec![a1])
        .await;

    wait_until(|| n2.mempool_len() == 1).await;
    assert_eq!(n2.mempool_ids(), n1.mempool_ids());
}
