mod common;

use std::sync::Arc;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::{Message, Node};
use tokio::sync::mpsc;

fn kunci(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

#[tokio::test]
async fn node_yang_offline_menyusul_chain_via_koneksi_tcp_nyata() {
    let _guard = common::lock_db();
    let pool_a = common::pool_db("ledger_test_rs_n1", 5).await;
    let pool_b = common::pool_db("ledger_test_rs_n2", 5).await;
    for pool in [&pool_a, &pool_b] {
        let ledger = Ledger::new(pool.clone());
        ledger.create_account(&alamat(1), 100).await.unwrap();
        ledger.create_account(&alamat(2), 0).await.unwrap();
    }
    let authority = Authority::new(vec!["rs1".into()]);
    let a = Arc::new(Node::with_config(
        "rs1",
        Ledger::new(pool_a),
        2,
        authority.clone(),
    ));
    let b = Arc::new(Node::with_config("rs2", Ledger::new(pool_b), 2, authority));
    for nonce in 1..=4 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, nonce).unwrap();
        a.submit(tx).await.unwrap();
    }
    a.process().await;
    assert_eq!(a.chain().len(), 3);

    // Node B was offline while both blocks were broadcast. On reconnect its
    // initial CHAINREQ must retrieve and apply the complete chain over TCP.
    let listen_a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let listen_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_a = listen_a.local_addr().unwrap().to_string();
    let addr_b = listen_b.local_addr().unwrap().to_string();
    a.clone().run(listen_a, vec![addr_b]).await;
    b.clone().run(listen_b, vec![addr_a]).await;

    for _ in 0..100 {
        if b.chain().len() == 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(b.chain().len(), 3, "node harus catch-up lewat jaringan TCP");
    assert_eq!(
        a.state_digest().await.unwrap(),
        b.state_digest().await.unwrap()
    );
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
    Arc::new(Node::with_config(
        id,
        l,
        2,
        Authority::new(vec!["rs1".into()]),
    ))
}

#[tokio::test]
async fn blok_melompat_memicu_permintaan_rantai_lalu_menyusul() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    for nonce in 1..=4 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, nonce).unwrap();
        n1.submit(tx).await.unwrap();
    }
    n1.process().await;
    assert_eq!(n1.chain().len(), 3);

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();

    // Blok 2 tiba tanpa blok 1: n2 tidak boleh menerapkannya, harus meminta rantai.
    let blok2 = n1.chain().blocks()[2].clone();
    n2.deliver("rs1", Message::Block { block: blok2 }, &out_tx)
        .await;
    assert_eq!(
        n2.chain().len(),
        1,
        "blok yang melompat tidak boleh diterapkan"
    );
    assert!(
        matches!(out_rx.recv().await, Some(Message::ChainReq)),
        "node harus meminta rantai saat ada celah"
    );

    // Peer menjawab dengan rantai penuh: n2 menyusul.
    let rantai = n1.chain().blocks().to_vec();
    n2.deliver("rs1", Message::Chain { blocks: rantai }, &out_tx)
        .await;
    assert_eq!(n2.chain().len(), 3);
    assert_eq!(
        n1.state_digest().await.unwrap(),
        n2.state_digest().await.unwrap()
    );
}
