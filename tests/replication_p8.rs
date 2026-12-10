mod common;

use std::sync::Arc;
use std::time::Duration;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::chain::ChainError;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::replication::SyncError;
use ledger_in_rust::signatures::SignedTx;
use tokio::net::TcpListener;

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

const MALIK: u8 = 1;
const KILAM: u8 = 2;
const ALICE: u8 = 3;

/// Semua node memakai satu validator: rs1. Hanya rs1 yang membuat blok.
/// Node lain menerima dan memvalidasi blok tersebut.
fn authority() -> Authority {
    Authority::new(vec!["rs1".into()])
}

/// Node dengan database sendiri, genesis yang sama, dan blok berisi 2 transaksi.
async fn node_baru(id: &str, nama_db: &str) -> Arc<Node> {
    let pool = common::pool_db(nama_db, 5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 1000).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();
    l.create_account(&alamat(ALICE), 0).await.unwrap();
    Arc::new(Node::with_config(id, l, 2, authority()))
}

/// Empat transfer malik ke kilam, nonce 1 sampai 4. Terbentuk dua blok.
async fn jalankan_empat_tx(n: &Node) {
    for nonce in 1..=4 {
        n.submit(tx(MALIK, &alamat(KILAM), 10, nonce)).await.unwrap();
    }
    n.process().await;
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

#[tokio::test]
async fn node_tertinggal_menyusul_lewat_sinkronisasi() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;
    jalankan_empat_tx(&n1).await;
    assert_eq!(n1.chain().len(), 3);
    assert_eq!(n2.chain().len(), 1);

    let diterapkan = n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    assert!(diterapkan);
    assert_eq!(n2.chain().len(), 3);
    assert_eq!(n2.ledger().get_balance(&alamat(KILAM)).await.unwrap(), Some(40));
    assert_eq!(n2.ledger().check_invariant().await.unwrap(), (1000, 1000));
}

#[tokio::test]
async fn digest_keadaan_berbeda_sebelum_dan_sama_sesudah_sinkron() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;
    jalankan_empat_tx(&n1).await;

    assert_ne!(n1.state_digest().await.unwrap(), n2.state_digest().await.unwrap());

    n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    assert_eq!(n1.state_digest().await.unwrap(), n2.state_digest().await.unwrap());
}

#[tokio::test]
async fn rantai_lebih_pendek_diabaikan() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;
    jalankan_empat_tx(&n1).await;

    let hanya_genesis = n1.chain().blocks()[..1].to_vec();
    let diterapkan = n2.sync_from(hanya_genesis).await.unwrap();

    assert!(!diterapkan);
    assert_eq!(n2.chain().len(), 1);
}

#[tokio::test]
async fn rantai_rusak_ditolak_tanpa_perubahan() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;
    jalankan_empat_tx(&n1).await;

    let mut blocks = n1.chain().blocks().to_vec();
    blocks[1].txs[0].amount = 500;

    let err = n2.sync_from(blocks).await.unwrap_err();
    assert_eq!(err, SyncError::Rantai(ChainError::HashTidakCocok { index: 1 }));
    assert_eq!(n2.chain().len(), 1);
    assert_eq!(n2.ledger().get_balance(&alamat(KILAM)).await.unwrap(), Some(0));
}

/// Equivocation: validator yang sama (rs1) membuat dua blok berbeda pada index yang sama,
/// di dua salinan database. Ini satu-satunya bentuk fork yang mungkin di PoA giliran tetap.
#[tokio::test]
async fn fork_ditolak_tanpa_perubahan() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs1", "ledger_test_rs_n2").await;
    jalankan_empat_tx(&n1).await;

    // n2 juga dikendalikan rs1, tetapi mengeksekusi transaksi lain sehingga blok 1-nya berbeda.
    n2.submit(tx(MALIK, &alamat(ALICE), 5, 1)).await.unwrap();
    n2.submit(tx(MALIK, &alamat(ALICE), 5, 2)).await.unwrap();
    n2.process().await;
    assert_eq!(n2.chain().len(), 2);

    let err = n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap_err();
    assert_eq!(err, SyncError::Fork { index: 1 });
    assert_eq!(n2.chain().len(), 2);
    assert_eq!(n2.ledger().get_balance(&alamat(ALICE)).await.unwrap(), Some(10));
}

#[tokio::test]
async fn mempool_usang_dibersihkan_setelah_sinkron() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;

    n2.submit(tx(MALIK, &alamat(KILAM), 10, 1)).await.unwrap();
    assert_eq!(n2.mempool_len(), 1);

    jalankan_empat_tx(&n1).await;
    n2.sync_from(n1.chain().blocks().to_vec()).await.unwrap();

    assert_eq!(n2.mempool_len(), 0, "nonce 1 sudah tercakup rantai, harus dibuang");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn node_baru_menyusul_lewat_jaringan() {
    let _g = common::lock_db();
    let n1 = node_baru("rs1", "ledger_test_rs_n1").await;
    jalankan_empat_tx(&n1).await;

    let la = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_1 = la.local_addr().unwrap().to_string();
    n1.clone().run(la, vec![]).await;

    let n2 = node_baru("rs2", "ledger_test_rs_n2").await;
    let lb = TcpListener::bind("127.0.0.1:0").await.unwrap();
    n2.clone().run(lb, vec![addr_1]).await;

    wait_until(|| n2.chain().len() == 3).await;
    assert_eq!(n1.state_digest().await.unwrap(), n2.state_digest().await.unwrap());
}
