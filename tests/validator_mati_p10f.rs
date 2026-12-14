mod common;

use std::sync::Arc;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::{Message, Node};
use tokio::sync::mpsc;

fn key(seed: u8) -> String {
    format!("{seed:02x}").repeat(32)
}

fn address(seed: u8) -> String {
    create_signed_tx("ed25519", &key(seed), &"f".repeat(40), 1, 1)
        .unwrap()
        .sender
}

fn authority() -> Authority {
    Authority::new(vec!["rs1".into(), "rs2".into()])
}

#[tokio::test]
async fn validator_yang_pulih_membuat_blok_dari_pending_selama_mati() {
    let _guard = common::lock_db();
    let pool1 = common::pool_db("ledger_test_rs_n1", 5).await;
    let pool2 = common::pool_db("ledger_test_rs_n2", 5).await;
    for pool in [&pool1, &pool2] {
        let ledger = Ledger::new(pool.clone());
        ledger.create_account(&address(1), 100).await.unwrap();
        ledger.create_account(&address(2), 0).await.unwrap();
    }

    // rs2 sedang mati ketika menjadi proposer untuk blok indeks 1.
    let rs1 = Arc::new(Node::with_config(
        "rs1",
        Ledger::new(pool1.clone()),
        2,
        authority(),
    ));
    for nonce in 1..=2 {
        let tx = create_signed_tx("ed25519", &key(1), &address(2), 10, nonce).unwrap();
        rs1.submit(tx).await.unwrap();
    }
    let report = rs1.process().await;
    assert_eq!(report.executed.len(), 2);
    assert_eq!(rs1.pending_block_len(), 2);
    assert_eq!(rs1.chain().len(), 1, "blok tidak boleh dibuat tanpa rs2");

    // rs2 hidup kembali dalam keadaan kosong dan menerima replay transaksi pending
    // yang dikirim sebagai bagian dari pesan SYNC saat koneksi terbentuk.
    let rs2 = Node::load("rs2", Ledger::new(pool2.clone()), 2, authority())
        .await
        .unwrap();
    let (out_tx, _out_rx) = mpsc::unbounded_channel();
    rs2.deliver(
        "rs1",
        Message::Sync {
            txs: rs1.pending_transactions(),
        },
        &out_tx,
    )
    .await;
    assert_eq!(rs2.mempool_len(), 2);

    let recovered = rs2.process().await;
    assert_eq!(recovered.executed.len(), 2);
    assert_eq!(rs2.chain().len(), 2, "rs2 harus membuat blok yang tertunda");

    rs1.sync_from(rs2.chain().blocks().to_vec()).await.unwrap();
    assert_eq!(rs1.chain().len(), 2);
    assert_eq!(rs1.pending_block_len(), 0);
    assert_eq!(
        rs1.ledger().get_balance(&address(1)).await.unwrap(),
        Some(80)
    );
    assert_eq!(
        rs1.ledger().get_balance(&address(2)).await.unwrap(),
        Some(20)
    );
    assert_eq!(rs1.ledger().check_invariant().await.unwrap(), (100, 100));
    assert_eq!(
        rs1.state_digest().await.unwrap(),
        rs2.state_digest().await.unwrap()
    );
}

#[tokio::test]
async fn nonce_lompat_tidak_masuk_pending_sampai_nonce_sebelumnya_tiba() {
    let _guard = common::lock_db();
    let pool = common::pool_db("ledger_test_rs_n1", 5).await;
    let ledger = Ledger::new(pool);
    ledger.create_account(&address(1), 100).await.unwrap();
    ledger.create_account(&address(2), 0).await.unwrap();
    let node = Node::with_config("rs1", ledger, 2, authority());

    let tx2 = create_signed_tx("ed25519", &key(1), &address(2), 10, 2).unwrap();
    node.submit(tx2).await.unwrap();
    let report = node.process().await;

    assert!(report.executed.is_empty());
    assert_eq!(node.pending_block_len(), 0);
    assert_eq!(node.mempool_len(), 1, "nonce 2 harus menunggu nonce 1");
    assert_eq!(node.chain().len(), 1);
}
