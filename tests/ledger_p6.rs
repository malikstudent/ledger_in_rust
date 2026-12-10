mod common;

use std::sync::MutexGuard;

use ledger_in_rust::auth::{create_signed_tx, AuthError};
use ledger_in_rust::ledger::{ExecError, Ledger};
use ledger_in_rust::signatures::SignedTx;

/// Kunci uji. Hanya untuk tes.
fn priv_hex() -> String {
    "01".repeat(32)
}

const RECEIVER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn tx(nonce: u64, amount: i64) -> SignedTx {
    create_signed_tx("ed25519", &priv_hex(), RECEIVER, amount, nonce).unwrap()
}

/// Pengirim tetap, diturunkan dari kunci uji.
fn alamat_pengirim() -> String {
    tx(1, 1).sender
}

async fn siapkan(saldo_pengirim: i64) -> (MutexGuard<'static, ()>, Ledger) {
    let (guard, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat_pengirim(), saldo_pengirim).await.unwrap();
    l.create_account(RECEIVER, 0).await.unwrap();
    (guard, l)
}

#[tokio::test]
async fn transfer_sah_mengubah_saldo_dan_nonce() {
    let (_g, l) = siapkan(100).await;
    l.execute_tx(&tx(1, 30)).await.unwrap();

    assert_eq!(l.get_balance(&alamat_pengirim()).await.unwrap(), Some(70));
    assert_eq!(l.get_balance(RECEIVER).await.unwrap(), Some(30));
    assert_eq!(l.get_nonce(&alamat_pengirim()).await.unwrap(), Some(1));
}

#[tokio::test]
async fn replay_transaksi_yang_sudah_dieksekusi_ditolak() {
    let (_g, l) = siapkan(100).await;
    l.execute_tx(&tx(1, 30)).await.unwrap();

    let err = l.execute_tx(&tx(1, 30)).await.unwrap_err();
    assert!(matches!(err, ExecError::NonceTerpakai { nonce: 1 }), "dapat: {err}");
    assert_eq!(l.get_balance(&alamat_pengirim()).await.unwrap(), Some(70));
}

#[tokio::test]
async fn nonce_melompat_ditolak() {
    let (_g, l) = siapkan(100).await;

    // Nonce 0 belum ada, jadi nonce 3 tidak boleh langsung dieksekusi.
    let err = l.execute_tx(&tx(3, 10)).await.unwrap_err();
    assert!(
        matches!(err, ExecError::NonceTidakBerurutan { diharapkan: 1, diterima: 3 }),
        "dapat: {err}"
    );
    assert_eq!(l.get_balance(&alamat_pengirim()).await.unwrap(), Some(100));
    assert_eq!(l.get_nonce(&alamat_pengirim()).await.unwrap(), Some(0));
}

#[tokio::test]
async fn overdraft_ditolak_tanpa_perubahan() {
    let (_g, l) = siapkan(100).await;

    let err = l.execute_tx(&tx(1, 150)).await.unwrap_err();
    assert!(matches!(err, ExecError::SaldoKurang { saldo: 100, nominal: 150 }), "dapat: {err}");
    assert_eq!(l.get_balance(&alamat_pengirim()).await.unwrap(), Some(100));
    assert_eq!(l.get_nonce(&alamat_pengirim()).await.unwrap(), Some(0));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn tanda_tangan_rusak_ditolak_sebelum_menyentuh_database() {
    let (_g, l) = siapkan(100).await;
    let mut rusak = tx(1, 30);
    rusak.signature = "00".repeat(64);

    let err = l.execute_tx(&rusak).await.unwrap_err();
    assert!(
        matches!(err, ExecError::Auth(AuthError::TandaTanganTidakValid)),
        "dapat: {err}"
    );
    assert_eq!(l.get_balance(&alamat_pengirim()).await.unwrap(), Some(100));
}

#[tokio::test]
async fn penerima_tidak_terdaftar_ditolak_tanpa_perubahan() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat_pengirim(), 100).await.unwrap();

    let err = l.execute_tx(&tx(1, 30)).await.unwrap_err();
    assert!(matches!(err, ExecError::AkunTidakAda(_)), "dapat: {err}");
    assert_eq!(l.get_balance(&alamat_pengirim()).await.unwrap(), Some(100));
    assert_eq!(l.get_nonce(&alamat_pengirim()).await.unwrap(), Some(0));
}

#[tokio::test]
async fn konservasi_setelah_beberapa_eksekusi() {
    let (_g, l) = siapkan(100).await;
    l.execute_tx(&tx(1, 30)).await.unwrap();
    l.execute_tx(&tx(2, 20)).await.unwrap();
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}
