mod common;

use std::sync::Arc;
use std::time::Duration;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
use tokio::net::TcpListener;

fn kunci(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

fn alamat(seed: u8) -> String {
    create_signed_tx("ed25519", &kunci(seed), &"f".repeat(40), 1, 1)
        .unwrap()
        .sender
}

async fn node_baru(id: &str, nama_db: &str) -> Arc<Node> {
    let pool = common::pool_db(nama_db, 5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(1), 100).await.unwrap();
    l.create_account(&alamat(2), 0).await.unwrap();
    Arc::new(Node::with_config(id, l, 2, Authority::new(vec!["rs1".into()])))
}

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
async fn blok_baru_disiarkan_ke_peer_tanpa_koneksi_ulang() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    let la = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let lb = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_a = la.local_addr().unwrap().to_string();
    let addr_b = lb.local_addr().unwrap().to_string();
    n1.clone().run(la, vec![addr_b]).await;
    n2.clone().run(lb, vec![addr_a]).await;
    wait_until(|| n1.peer_ids().len() == 1 && n2.peer_ids().len() == 1).await;

    // Dua transaksi dari malik ke alamat 2, dikirim ke rs1 yang bergiliran membuat blok.
    for nonce in 1..=2 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 5, nonce).unwrap();
        n1.submit(tx).await.unwrap();
    }
    n1.process().await;

    wait_until(|| n2.chain().len() == 2).await;
    assert_eq!(n1.state_digest().await.unwrap(), n2.state_digest().await.unwrap());
}
