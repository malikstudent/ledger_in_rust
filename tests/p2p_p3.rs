use std::sync::Arc;
use std::time::Duration;

use ledger_in_rust::auth::{create_signed_tx, AuthError};
use ledger_in_rust::mempool::Mempool;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::SignedTx;
use tokio::net::TcpListener;

/// Kunci uji. Hanya untuk tes, jangan pernah dipakai untuk dana sungguhan.
fn priv_hex() -> String {
    "01".repeat(32)
}

fn tx(nonce: u64) -> SignedTx {
    create_signed_tx("ed25519", &priv_hex(), &"b".repeat(40), 5, nonce).unwrap()
}

/// Membuat node dan listener di port kosong. Alamat dikembalikan untuk dipakai sebagai peer.
async fn node(id: &str) -> (Arc<Node>, TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    (Arc::new(Node::new(id)), listener, addr)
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

#[test]
fn mempool_tolak_tx_palsu_duplikat_dan_tanda_tangan_rusak() {
    let mut mp = Mempool::default();
    assert_eq!(mp.add(tx(1)), Ok(true));
    assert_eq!(mp.add(tx(1)), Ok(false));

    let mut palsu = tx(2);
    palsu.amount = 6; // isi diubah, tx_id tetap
    assert_eq!(mp.add(palsu), Err(AuthError::TxIdTidakCocok));

    let mut rusak = tx(3);
    rusak.signature = "00".repeat(64);
    assert_eq!(mp.add(rusak), Err(AuthError::TandaTanganTidakValid));

    assert_eq!(mp.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gossip_menyebarkan_tx_ke_peer() {
    let (a, la, addr_a) = node("node1").await;
    let (b, lb, addr_b) = node("node2").await;
    a.clone().run(la, vec![addr_b]).await;
    b.clone().run(lb, vec![addr_a]).await;

    wait_until(|| a.peer_ids().len() == 1 && b.peer_ids().len() == 1).await;

    a.submit(tx(1)).unwrap();
    wait_until(|| b.mempool_len() == 1).await;
    assert_eq!(a.mempool_len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn topologi_a_b_c_tanpa_loop() {
    let (n1, l1, a1) = node("node1").await;
    let (n2, l2, a2) = node("node2").await;
    let (n3, l3, a3) = node("node3").await;

    // Rantai: node1 - node2 - node3. node1 dan node3 tidak terhubung langsung.
    n1.clone().run(l1, vec![a2.clone()]).await;
    n2.clone().run(l2, vec![a1.clone(), a3.clone()]).await;
    n3.clone().run(l3, vec![a2.clone()]).await;

    wait_until(|| n1.peer_ids().len() == 1 && n2.peer_ids().len() == 2 && n3.peer_ids().len() == 1)
        .await;

    n1.submit(tx(1)).unwrap();
    wait_until(|| n3.mempool_len() == 1).await;

    // Beri waktu cukup untuk kemungkinan loop. Setiap node tetap hanya punya satu salinan.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(n1.mempool_len(), 1);
    assert_eq!(n2.mempool_len(), 1);
    assert_eq!(n3.mempool_len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn node_yang_bergabung_menerima_mempool_lewat_sync() {
    let (n1, l1, a1) = node("node1").await;
    n1.submit(tx(1)).unwrap(); // transaksi masuk sebelum ada peer
    n1.clone().run(l1, vec![]).await;

    let (n2, l2, _a2) = node("node2").await;
    n2.clone().run(l2, vec![a1]).await;

    wait_until(|| n2.mempool_len() == 1).await;
    assert_eq!(n2.mempool_ids(), n1.mempool_ids());
}
