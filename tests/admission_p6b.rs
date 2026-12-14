mod common;

use std::sync::MutexGuard;

use ledger_in_rust::auth::{create_signed_tx, AuthError};
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::mempool::AdmissionError;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::SignedTx;

const RECEIVER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn priv_hex() -> String {
    "01".repeat(32)
}

fn tx(nonce: u64, amount: i64) -> SignedTx {
    create_signed_tx("ed25519", &priv_hex(), RECEIVER, amount, nonce).unwrap()
}

fn pengirim() -> String {
    tx(1, 1).sender
}

async fn node_dengan_saldo(saldo: i64) -> (MutexGuard<'static, ()>, Node) {
    let (guard, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&pengirim(), saldo).await.unwrap();
    l.create_account(RECEIVER, 0).await.unwrap();
    (guard, Node::new("node1", l))
}

#[tokio::test]
async fn admission_menolak_saldo_tersedia_tidak_cukup() {
    let (_g, node) = node_dengan_saldo(100).await;
    // Saldo 100, transaksi tertunda 80. Transaksi baru 80 harus ditolak.
    assert_eq!(node.submit(tx(1, 80)).await.unwrap(), true);
    assert_eq!(
        node.submit(tx(2, 80)).await.unwrap_err(),
        AdmissionError::SaldoTersediaKurang { tersedia: 20, nominal: 80 }
    );
    assert_eq!(node.mempool_len(), 1);
}

#[tokio::test]
async fn admission_menolak_nonce_ganda_di_mempool() {
    let (_g, node) = node_dengan_saldo(100).await;
    assert_eq!(node.submit(tx(1, 10)).await.unwrap(), true);
    // Nonce sama, isi berbeda: tx_id berbeda, tapi (pengirim, nonce) sudah tertunda.
    assert_eq!(
        node.submit(tx(1, 20)).await.unwrap_err(),
        AdmissionError::NonceGandaDiMempool { nonce: 1 }
    );
    assert_eq!(node.mempool_len(), 1);
}

#[tokio::test]
async fn admission_menolak_nonce_yang_sudah_terpakai() {
    let (_g, node) = node_dengan_saldo(100).await;
    node.submit(tx(1, 30)).await.unwrap();
    node.process().await;
    assert_eq!(
        node.submit(tx(1, 30)).await.unwrap_err(),
        AdmissionError::NonceTerpakai { nonce: 1 }
    );
}

#[tokio::test]
async fn admission_menolak_pengirim_tidak_terdaftar() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(RECEIVER, 0).await.unwrap();
    let node = Node::new("node1", l);
    assert_eq!(
        node.submit(tx(1, 10)).await.unwrap_err(),
        AdmissionError::AkunTidakAda(pengirim())
    );
}

#[tokio::test]
async fn admission_menolak_penerima_tidak_terdaftar() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&pengirim(), 100).await.unwrap();
    let node = Node::new("node1", l);
    assert_eq!(
        node.submit(tx(1, 10)).await.unwrap_err(),
        AdmissionError::AkunTidakAda(RECEIVER.to_string())
    );
}

#[tokio::test]
async fn admission_menolak_tx_id_palsu() {
    let (_g, node) = node_dengan_saldo(100).await;
    let mut palsu = tx(1, 10);
    palsu.amount = 11; // isi berubah, tx_id tetap
    assert_eq!(
        node.submit(palsu).await.unwrap_err(),
        AdmissionError::Auth(AuthError::TxIdTidakCocok)
    );
    assert_eq!(node.mempool_len(), 0);
}

#[tokio::test]
async fn admission_menolak_tanda_tangan_rusak() {
    let (_g, node) = node_dengan_saldo(100).await;
    let mut rusak = tx(1, 10);
    rusak.signature = "00".repeat(64);
    assert_eq!(
        node.submit(rusak).await.unwrap_err(),
        AdmissionError::Auth(AuthError::TandaTanganTidakValid)
    );
    assert_eq!(node.mempool_len(), 0);
}

#[tokio::test]
async fn processor_menunggu_celah_nonce() {
    let (_g, node) = node_dengan_saldo(100).await;
    // Nonce 2 datang lebih dulu, nonce 1 belum ada.
    assert_eq!(node.submit(tx(2, 10)).await.unwrap(), true);
    let report = node.process().await;
    assert!(report.executed.is_empty());
    assert_eq!(node.mempool_len(), 1, "nonce 2 harus menunggu");

    // Setelah nonce 1 masuk, keduanya dieksekusi berurutan.
    node.submit(tx(1, 10)).await.unwrap();
    let report = node.process().await;
    assert_eq!(report.executed.len(), 2);
    assert_eq!(node.mempool_len(), 0);
}

#[tokio::test]
async fn processor_membuang_transaksi_usang() {
    let (_g, node) = node_dengan_saldo(100).await;
    // Transaksi masuk saat masih valid.
    node.submit(tx(1, 30)).await.unwrap();
    // Node lain mengeksekusi nonce 1 langsung ke database. Mempool node ini belum tahu.
    node.ledger().execute_tx(&tx(1, 30)).await.unwrap();

    let report = node.process().await;
    assert_eq!(report.ditolak.len(), 1);
    assert_eq!(report.ditolak[0].tx_id, tx(1, 30).tx_id);
    assert!(report.executed.is_empty());
    assert_eq!(node.mempool_len(), 0);
}

#[tokio::test]
async fn processor_melaporkan_tx_yang_gagal_eksekusi() {
    let (_g, node) = node_dengan_saldo(100).await;
    node.submit(tx(1, 30)).await.unwrap();
    // Penerima dihapus dari database setelah admission, sehingga eksekusi gagal.
    sqlx::query("DELETE FROM accounts WHERE id = $1")
        .bind(RECEIVER)
        .execute(node.ledger().pool())
        .await
        .unwrap();

    let report = node.process().await;
    assert_eq!(report.ditolak.len(), 1);
    assert_eq!(node.mempool_len(), 0);
}
