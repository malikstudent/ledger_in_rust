mod common;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::chain::{timestamp_of, Chain, ChainError, GENESIS_PREV_HASH};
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

// ---------- Tes murni rantai (tanpa database) ----------

#[test]
fn rantai_baru_hanya_genesis_dan_valid() {
    let c = Chain::new();
    assert_eq!(c.len(), 1);
    assert_eq!(c.blocks()[0].index, 0);
    assert_eq!(c.blocks()[0].previous_hash, GENESIS_PREV_HASH);
    assert!(c.blocks()[0].txs.is_empty());
    assert!(c.validate().is_ok());
}

#[test]
fn blok_dengan_isi_sama_menghasilkan_hash_sama() {
    let txs = vec![tx(0x01, &alamat(0x02), 5, 1), tx(0x01, &alamat(0x02), 7, 2)];
    let mut a = Chain::new();
    let mut b = Chain::new();
    a.append(txs.clone());
    b.append(txs);
    assert_eq!(a.blocks()[1].hash, b.blocks()[1].hash);
}

#[test]
fn timestamp_deterministik_dari_index() {
    assert_eq!(timestamp_of(3), timestamp_of(3));
    assert!(timestamp_of(4) > timestamp_of(3));
}

#[test]
fn rantai_dengan_blok_valid_diterima() {
    let mut c = Chain::new();
    c.append(vec![tx(0x01, &alamat(0x02), 5, 1)]);
    c.append(vec![tx(0x01, &alamat(0x02), 5, 2)]);
    assert_eq!(c.len(), 3);
    assert!(c.validate().is_ok());
}

#[test]
fn mengubah_tx_di_blok_lama_terdeteksi() {
    let mut c = Chain::new();
    c.append(vec![tx(0x01, &alamat(0x02), 5, 1)]);
    c.append(vec![tx(0x01, &alamat(0x02), 5, 2)]);

    let mut blocks = c.blocks().to_vec();
    blocks[1].txs[0].amount = 500;
    let rusak = Chain::from_blocks(blocks);

    assert_eq!(rusak.validate(), Err(ChainError::HashTidakCocok { index: 1 }));
}

#[test]
fn mengubah_tanda_tangan_di_blok_lama_terdeteksi() {
    let mut c = Chain::new();
    c.append(vec![tx(0x01, &alamat(0x02), 5, 1)]);

    let mut blocks = c.blocks().to_vec();
    blocks[1].txs[0].signature = "00".repeat(64);
    let rusak = Chain::from_blocks(blocks);

    assert_eq!(rusak.validate(), Err(ChainError::HashTidakCocok { index: 1 }));
}

#[test]
fn mengubah_previous_hash_terdeteksi() {
    let mut c = Chain::new();
    c.append(vec![tx(0x01, &alamat(0x02), 5, 1)]);
    c.append(vec![tx(0x01, &alamat(0x02), 5, 2)]);

    let mut blocks = c.blocks().to_vec();
    blocks[2].previous_hash = "ab".repeat(32);
    let rusak = Chain::from_blocks(blocks);

    assert_eq!(rusak.validate(), Err(ChainError::PrevHashTidakCocok { index: 2 }));
}

// ---------- Tes terintegrasi dengan node dan database ----------

#[tokio::test]
async fn blok_terbentuk_otomatis_saat_mencapai_n() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(0x01), 100).await.unwrap();
    l.create_account(&alamat(0x02), 0).await.unwrap();
    let node = Node::with_block_size("node1", l, 2);

    node.submit(tx(0x01, &alamat(0x02), 10, 1)).await.unwrap();
    node.submit(tx(0x01, &alamat(0x02), 10, 2)).await.unwrap();
    node.process().await;

    assert_eq!(node.chain().len(), 2, "genesis plus satu blok");
    assert_eq!(node.chain().blocks()[1].txs.len(), 2);
    assert_eq!(node.pending_block_len(), 0);
    assert!(node.chain().validate().is_ok());
}

#[tokio::test]
async fn sisa_di_bawah_n_tidak_hilang_dan_saldo_tetap_benar() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(0x01), 100).await.unwrap();
    l.create_account(&alamat(0x02), 0).await.unwrap();
    let node = Node::with_block_size("node1", l, 2);

    for nonce in 1..=3 {
        node.submit(tx(0x01, &alamat(0x02), 10, nonce)).await.unwrap();
    }
    let report = node.process().await;

    assert_eq!(report.executed.len(), 3, "ketiga transaksi tereksekusi");
    assert_eq!(node.chain().len(), 2, "hanya satu blok penuh yang terbentuk");
    assert_eq!(node.pending_block_len(), 1, "satu transaksi menunggu blok berikutnya");
    assert_eq!(node.ledger().get_balance(&alamat(0x02)).await.unwrap(), Some(30));
    assert_eq!(node.ledger().check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn pembentukan_blok_tidak_mengubah_invarian() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(0x01), 100).await.unwrap();
    l.create_account(&alamat(0x02), 0).await.unwrap();
    let node = Node::with_block_size("node1", l, 2);

    node.submit(tx(0x01, &alamat(0x02), 10, 1)).await.unwrap();
    node.submit(tx(0x01, &alamat(0x02), 10, 2)).await.unwrap();
    node.process().await;

    assert_eq!(node.ledger().check_invariant().await.unwrap(), (100, 100));
}
