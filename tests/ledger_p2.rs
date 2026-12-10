mod common;

use std::sync::Arc;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::ledger::Ledger;
use sqlx::postgres::PgPoolOptions;

fn kunci(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

fn alamat(seed: u8) -> String {
    create_signed_tx("ed25519", &kunci(seed), &"f".repeat(40), 1, 1)
        .unwrap()
        .sender
}

const MALIK: u8 = 0x01;
const KILAM: u8 = 0x02;

/// 20 transaksi bertanda tangan paralel, semuanya nonce 1 dari pengirim yang sama,
/// dengan nominal berbeda sehingga tx_id-nya juga berbeda. Hanya satu yang boleh berhasil.
/// Ini bukti anti-double-spend: nonce yang sama tidak bisa dieksekusi dua kali.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dua_puluh_tx_nonce_sama_paralel_tepat_satu_berhasil() {
    let (_g, pool, _url) = common::pool_bersih(20).await;
    let l = Arc::new(Ledger::new(pool));
    l.create_account(&alamat(MALIK), 100).await.unwrap();
    l.create_account(&alamat(KILAM), 0).await.unwrap();

    let mut handles = Vec::new();
    for i in 1..=20i64 {
        let l = Arc::clone(&l);
        let tx = create_signed_tx("ed25519", &kunci(MALIK), &alamat(KILAM), i, 1).unwrap();
        handles.push(tokio::spawn(async move { l.execute_tx(&tx).await.is_ok() }));
    }

    let mut sukses = 0;
    for h in handles {
        if h.await.unwrap() {
            sukses += 1;
        }
    }

    assert_eq!(sukses, 1, "tepat satu transaksi nonce 1 yang boleh berhasil");
    assert_eq!(l.get_nonce(&alamat(MALIK)).await.unwrap(), Some(1));
    let saldo = l.get_balance(&alamat(MALIK)).await.unwrap().unwrap();
    let nominal_terpakai = 100 - saldo;
    assert!((1..=20).contains(&nominal_terpakai), "saldo berkurang sekali saja, dapat {nominal_terpakai}");
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100));
}

/// 10 permintaan membuat akun yang sama secara paralel. Hanya satu yang boleh berhasil.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn genesis_paralel_akun_sama_hanya_satu_berhasil() {
    let (_g, pool, _url) = common::pool_bersih(20).await;
    let l = Arc::new(Ledger::new(pool));

    let mut handles = Vec::new();
    for _ in 0..10 {
        let l = Arc::clone(&l);
        handles.push(tokio::spawn(async move {
            l.create_account(&alamat(MALIK), 100).await.is_ok()
        }));
    }

    let mut sukses = 0;
    for h in handles {
        if h.await.unwrap() {
            sukses += 1;
        }
    }

    assert_eq!(sukses, 1, "tepat satu genesis yang boleh berhasil");
    assert_eq!(l.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));
    assert_eq!(l.check_invariant().await.unwrap(), (100, 100), "minted tidak boleh terhitung dua kali");
}

/// Dua Ledger dengan pool terpisah, seperti dua node yang berbagi database.
/// Eksekusi dari node B harus langsung terlihat di node A.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dua_node_berbagi_database_saling_melihat_perubahan() {
    let (_g, pool_a, url) = common::pool_bersih(5).await;
    let node_a = Ledger::new(pool_a);
    let pool_b = PgPoolOptions::new().max_connections(5).connect(&url).await.unwrap();
    let node_b = Ledger::new(pool_b);

    node_a.create_account(&alamat(MALIK), 100).await.unwrap();
    node_a.create_account(&alamat(KILAM), 0).await.unwrap();
    assert_eq!(node_b.get_balance(&alamat(MALIK)).await.unwrap(), Some(100));

    let tx = create_signed_tx("ed25519", &kunci(MALIK), &alamat(KILAM), 30, 1).unwrap();
    node_b.execute_tx(&tx).await.unwrap();

    assert_eq!(node_a.get_balance(&alamat(MALIK)).await.unwrap(), Some(70));
    assert_eq!(node_a.get_balance(&alamat(KILAM)).await.unwrap(), Some(30));
}
