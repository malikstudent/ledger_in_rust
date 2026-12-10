mod common;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::ledger::{ExecError, Ledger};
use ledger_in_rust::signatures::SignedTx;

/// Kunci uji deterministik. Seed berbeda menghasilkan alamat berbeda.
fn kunci(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

/// Alamat dari kunci uji, untuk akun genesis.
fn alamat(seed: u8) -> String {
    create_signed_tx("ed25519", &kunci(seed), &"f".repeat(40), 1, 1)
        .unwrap()
        .sender
}

/// Transaksi bertanda tangan dari seed ke penerima, dengan nonce yang diberikan.
fn tx(seed: u8, penerima: &str, amount: i64, nonce: u64) -> SignedTx {
    create_signed_tx("ed25519", &kunci(seed), penerima, amount, nonce).unwrap()
}

const MALIK: u8 = 0x01;
const KILAM: u8 = 0x02;
const ALICE: u8 = 0x03;

#[tokio::test]
async fn saldo_awal_dan_invarian_awal() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();

    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.get_balance(&alamat(KILAM)).await.unwrap(), Some(0));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn transfer_mengubah_saldo_kedua_akun() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();

    l.execute_tx(&tx(MALIK, &alamat(KILAM), 30, 1)).await.unwrap();

    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(70));
    assert_eq!(l.get_balance(&alamat(KILAM)).await.unwrap(), Some(30));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn konservasi_setelah_beberapa_transfer() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();
    l.create_account(&alamat(ALICE), 50).await.unwrap();

    l.execute_tx(&tx(MALIK, &alamat(KILAM), 40, 1)).await.unwrap();
    l.execute_tx(&tx(KILAM, &alamat(ALICE), 10, 1)).await.unwrap();
    l.execute_tx(&tx(ALICE, &alamat(MALIK), 25, 1)).await.unwrap();

    assert_eq!(l.check_invariant().await.unwrap(), (150, 150));
}

#[tokio::test]
async fn overdraft_ditolak_tanpa_perubahan() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();

    let err = l.execute_tx(&tx(MALIK, &alamat(KILAM), 150, 1)).await.unwrap_err();
    assert!(matches!(err, ExecError::SaldoKurang { saldo: 100, nominal: 150 }), "dapat: {err}");
    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.get_nonce(&alamat(MALIK)).await.unwrap(), Some(0));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn nominal_nol_dan_negatif_ditolak() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();

    let nol = l.execute_tx(&tx(MALIK, &alamat(KILAM), 0, 1)).await.unwrap_err();
    assert!(matches!(nol, ExecError::NominalTidakValid), "dapat: {nol}");
    let negatif = l.execute_tx(&tx(MALIK, &alamat(KILAM), -5, 1)).await.unwrap_err();
    assert!(matches!(negatif, ExecError::NominalTidakValid), "dapat: {negatif}");

    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn genesis_saldo_negatif_ditolak() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);

    assert!(l.create_account(&alamat(MALIK), -1).await.is_err());

    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), None);
    assert_eq!(l.check_invariant().await.unwrap(), (0, 0));
}

#[tokio::test]
async fn transfer_ke_diri_sendiri_ditolak() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();

    let err = l.execute_tx(&tx(MALIK, &alamat(MALIK), 10, 1)).await.unwrap_err();
    assert!(matches!(err, ExecError::TransferKeDiriSendiri), "dapat: {err}");
    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn akun_penerima_tidak_ada_ditolak_tanpa_perubahan() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();

    let err = l.execute_tx(&tx(MALIK, &alamat(KILAM), 10, 1)).await.unwrap_err();
    assert!(matches!(err, ExecError::AkunTidakAda(_)), "dapat: {err}");
    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.get_nonce(&alamat(MALIK)).await.unwrap(), Some(0));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

#[tokio::test]
async fn akun_duplikat_ditolak() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    let l = Ledger::new(pool);
    l.create_account(&alamat(MALIK), 100).await.unwrap();

    assert!(l.create_account(&alamat(MALIK), 500).await.is_err());

    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}
