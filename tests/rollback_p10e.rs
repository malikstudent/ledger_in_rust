mod common;

use std::sync::Arc;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::SignedTx;

fn kunci(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

fn alamat(seed: u8) -> String {
    create_signed_tx("ed25519", &kunci(seed), &"f".repeat(40), 1, 1)
        .unwrap()
        .sender
}

fn tx(seed: u8, penerima: &str, amount: i64, nonce: u64) -> SignedTx {
    create_signed_tx("ed25519", &kunci(seed), penerima, amount, nonce).unwrap()
}

/// Tiga akun dengan saldo awal sama di setiap node: malik (1), kilam/alamat(2), alice (3).
async fn node_baru(id: &str, nama_db: &str) -> Arc<Node> {
    let pool = common::pool_db(nama_db, 5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(1), 100).await.unwrap();
    l.create_account(&alamat(2), 0).await.unwrap();
    l.create_account(&alamat(3), 100).await.unwrap();
    Arc::new(Node::with_config(
        id,
        l,
        2,
        Authority::new(vec!["rs1".into()]),
    ))
}

#[tokio::test]
async fn tertinggal_mengeksekusi_ulang_otomatis_setelah_sinkron() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    // n2 mengeksekusi dua transaksi malik yang belum masuk blok.
    for nonce in 1..=2 {
        n2.submit(tx(1, &alamat(2), 10, nonce)).await.unwrap();
    }
    n2.process().await;
    assert_eq!(n2.ledger().get_balance(&alamat(1)).await.unwrap(), Some(80));

    // n1 membentuk satu blok dari dua transaksi alice.
    for nonce in 1..=2 {
        n1.submit(tx(3, &alamat(2), 10, nonce)).await.unwrap();
    }
    n1.process().await;
    assert_eq!(n1.chain().len(), 2);

    n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    assert_eq!(n2.mempool_len(), 0, "transaksi malik harus dieksekusi ulang otomatis");
    assert_eq!(n2.ledger().get_balance(&alamat(1)).await.unwrap(), Some(80));
    assert_eq!(n2.ledger().get_nonce(&alamat(1)).await.unwrap(), Some(2));
    assert_eq!(n2.ledger().get_balance(&alamat(2)).await.unwrap(), Some(40));
    assert_eq!(n2.ledger().get_balance(&alamat(3)).await.unwrap(), Some(80));
    assert_eq!(n2.ledger().check_invariant().await.unwrap(), (200, 200));
}

#[tokio::test]
async fn pending_banyak_pengirim_dikembalikan_dan_dieksekusi_ulang() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    // n2 mengeksekusi satu transaksi malik dan satu transaksi alice, keduanya pending.
    n2.submit(tx(1, &alamat(2), 10, 1)).await.unwrap();
    n2.submit(tx(3, &alamat(2), 5, 1)).await.unwrap();
    n2.process().await;
    assert_eq!(n2.pending_block_len(), 2);

    // n1 membentuk blok dengan dua transaksi malik. Transaksi alice tidak ada di rantai.
    for nonce in 1..=2 {
        n1.submit(tx(1, &alamat(2), 10, nonce)).await.unwrap();
    }
    n1.process().await;

    n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    assert_eq!(n2.mempool_len(), 0, "transaksi alice harus dieksekusi ulang, malik sudah tercakup");
    assert_eq!(n2.ledger().get_balance(&alamat(1)).await.unwrap(), Some(80));
    assert_eq!(n2.ledger().get_nonce(&alamat(1)).await.unwrap(), Some(2));
    assert_eq!(n2.ledger().get_balance(&alamat(3)).await.unwrap(), Some(95));
    assert_eq!(n2.ledger().get_nonce(&alamat(3)).await.unwrap(), Some(1));
    assert_eq!(n2.ledger().get_balance(&alamat(2)).await.unwrap(), Some(25));
    assert_eq!(n2.ledger().check_invariant().await.unwrap(), (200, 200));
}
