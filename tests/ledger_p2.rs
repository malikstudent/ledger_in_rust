mod common;

use ledger_in_rust::ledger::Ledger;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;

/// 20 transfer paralel, masing-masing 10, dari saldo 100.
/// Hanya 10 yang boleh berhasil. Sisanya harus ditolak oleh CHECK (balance >= 0).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dua_puluh_transfer_paralel_tepat_sepuluh_berhasil() {
    let (_g, pool, _url) = common::pool_bersih(20).await;
    let l = Arc::new(Ledger::new(pool));
    l.create_account("malik", 100).await.unwrap();
    l.create_account("kilam", 0).await.unwrap();

    let mut handles = Vec::new();
    for _ in 0..20 {
        let l = Arc::clone(&l);
        handles.push(tokio::spawn(async move {
            l.execute_transfer("malik", "kilam", 10).await.is_ok()
        }));
    }

    let mut sukses = 0;
    for h in handles {
        if h.await.unwrap() {
            sukses += 1;
        }
    }

    assert_eq!(sukses, 10, "tepat 10 transfer yang boleh berhasil");
    assert_eq!(l.get_balance("malik").await.unwrap(), Some(0));
    assert_eq!(l.get_balance("kilam").await.unwrap(), Some(100));
    let (saldo, minted) = l.check_invariant().await.unwrap();
    assert_eq!((saldo, minted), (100, 100));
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
            l.create_account("malik", 100).await.is_ok()
        }));
    }

    let mut sukses = 0;
    for h in handles {
        if h.await.unwrap() {
            sukses += 1;
        }
    }

    assert_eq!(sukses, 1, "tepat satu genesis yang boleh berhasil");
    assert_eq!(l.get_balance("malik").await.unwrap(), Some(100));
    let (saldo, minted) = l.check_invariant().await.unwrap();
    assert_eq!((saldo, minted), (100, 100), "minted tidak boleh terhitung dua kali");
}

/// Dua Ledger dengan pool terpisah, seperti dua node yang berbagi database.
/// Perubahan dari satu node harus langsung terlihat di node lain.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dua_node_berbagi_database_saling_melihat_perubahan() {
    let (_g, pool_a, url) = common::pool_bersih(5).await;
    let node_a = Ledger::new(pool_a);
    let pool_b = PgPoolOptions::new().max_connections(5).connect(&url).await.unwrap();
    let node_b = Ledger::new(pool_b);

    node_a.create_account("malik", 100).await.unwrap();
    node_a.create_account("kilam", 0).await.unwrap();

    assert_eq!(node_b.get_balance("malik").await.unwrap(), Some(100));

    node_b.execute_transfer("malik", "kilam", 30).await.unwrap();

    assert_eq!(node_a.get_balance("malik").await.unwrap(), Some(70));
    assert_eq!(node_a.get_balance("kilam").await.unwrap(), Some(30));
}
