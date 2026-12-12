mod common;

use std::sync::Arc;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;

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
    Arc::new(Node::with_config(
        id,
        l,
        2,
        Authority::new(vec!["rs1".into()]),
    ))
}

#[tokio::test]
async fn tertinggal_dengan_pending_tetap_bisa_menyusul() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    // n2 mengeksekusi nonce 1 sendiri (pending 1, belum jadi blok).
    let tx1 = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, 1).unwrap();
    n2.submit(tx1.clone()).await.unwrap();
    n2.process().await;
    assert_eq!(n2.pending_block_len(), 1);

    // n1 membentuk dua blok dengan nonce 1 sampai 4.
    for nonce in 1..=4 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, nonce).unwrap();
        n1.submit(tx).await.unwrap();
    }
    n1.process().await;
    assert_eq!(n1.chain().len(), 3);

    // n2 harus menerima rantai n1, membuang pending-nya, dan menyusul.
    let diterapkan = n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();
    assert!(diterapkan);
    assert_eq!(n2.chain().len(), 3);
    assert_eq!(n2.pending_block_len(), 0, "pending harus dibuang setelah sinkron");
    assert_eq!(
        n1.state_digest().await.unwrap(),
        n2.state_digest().await.unwrap()
    );
}

#[tokio::test]
async fn tidak_ada_eksekusi_ganda_setelah_sinkron() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    let tx1 = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, 1).unwrap();
    n2.submit(tx1.clone()).await.unwrap();
    n2.process().await;

    for nonce in 1..=2 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, nonce).unwrap();
        n1.submit(tx).await.unwrap();
    }
    n1.process().await;

    n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    // Saldo harus tepat 100 - 2 x 10, bukan 100 - 3 x 10.
    assert_eq!(n2.ledger().get_balance(&alamat(2)).await.unwrap(), Some(20));
    assert_eq!(n2.ledger().get_nonce(&alamat(1)).await.unwrap(), Some(2));
    assert_eq!(n2.ledger().check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn transaksi_pending_yang_belum_masuk_rantai_kembali_ke_mempool() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    // n2 mengeksekusi nonce 1 dan 2 (dengan block_size 2, ini membentuk blok sendiri
    // hanya jika n2 bergiliran; di sini n2 bukan validator, jadi keduanya tetap pending).
    for nonce in 1..=2 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, nonce).unwrap();
        n2.submit(tx).await.unwrap();
    }
    n2.process().await;
    assert_eq!(n2.pending_block_len(), 2);

    // n1 membentuk blok 1 dengan nonce 1 dan 2 yang sama.
    for nonce in 1..=2 {
        let tx = create_signed_tx("ed25519", &kunci(1), &alamat(2), 10, nonce).unwrap();
        n1.submit(tx).await.unwrap();
    }
    n1.process().await;

    n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    assert_eq!(n2.pending_block_len(), 0);
    assert_eq!(n2.mempool_len(), 0, "nonce yang sudah tercakup rantai tidak boleh tinggal di mempool");
    assert_eq!(n2.ledger().get_balance(&alamat(2)).await.unwrap(), Some(20));
}
