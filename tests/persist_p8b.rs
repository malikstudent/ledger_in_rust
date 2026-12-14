mod common;

use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::ledger::Ledger;
use ledger_in_rust::p2p::Node;
use ledger_in_rust::signatures::SignedTx;
use sqlx::PgPool;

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

async fn siapkan(pool: &PgPool) {
    let l = Ledger::new(pool.clone());
    l.create_account(&alamat(1), 100).await.unwrap();
    l.create_account(&alamat(2), 0).await.unwrap();
}

#[tokio::test]
async fn blok_dan_saldo_bertahan_setelah_restart() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    siapkan(&pool).await;
    let auth = Authority::new(vec!["rs1".into()]);

    let n1 = Node::with_config("rs1", Ledger::new(pool.clone()), 2, auth.clone());
    for nonce in 1..=2 {
        n1.submit(tx(1, &alamat(2), 10, nonce)).await.unwrap();
    }
    let rep = n1.process().await;
    assert_eq!(rep.executed.len(), 2);
    assert_eq!(n1.chain().len(), 2);
    let digest = n1.state_digest().await.unwrap();
    drop(n1);

    let n2 = Node::load("rs1", Ledger::new(pool.clone()), 2, auth).await.unwrap();
    assert_eq!(n2.chain().len(), 2, "blok harus dimuat dari database");
    assert_eq!(n2.state_digest().await.unwrap(), digest, "keadaan harus identik");
    assert_eq!(n2.pending_block_len(), 0);
}

#[tokio::test]
async fn transaksi_pending_bertahan_setelah_restart_tanpa_mengubah_saldo() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    siapkan(&pool).await;
    let auth = Authority::new(vec!["rs1".into()]);

    let n1 = Node::with_config("rs1", Ledger::new(pool.clone()), 3, auth.clone());
    for nonce in 1..=2 {
        n1.stage(tx(1, &alamat(2), 10, nonce)).await.unwrap();
    }
    n1.process().await;
    assert_eq!(n1.mempool_len(), 2);
    assert_eq!(n1.ledger().get_balance(&alamat(1)).await.unwrap(), Some(100));
    assert_eq!(n1.ledger().get_balance(&alamat(2)).await.unwrap(), Some(0));
    assert_eq!(n1.chain().len(), 1);
    drop(n1);

    let n2 = Node::load("rs1", Ledger::new(pool.clone()), 3, auth).await.unwrap();
    assert_eq!(n2.mempool_len(), 2, "transaksi pending harus dimuat dari database");
    assert!(n2.is_staged(&tx(1, &alamat(2), 10, 1).tx_id));
    n2.process().await;
    assert_eq!(n2.chain().len(), 1, "transaksi belum dikonfirmasi tidak masuk blok");
    assert_eq!(n2.ledger().get_balance(&alamat(1)).await.unwrap(), Some(100));
    assert_eq!(n2.ledger().get_balance(&alamat(2)).await.unwrap(), Some(0));
}

#[tokio::test]
async fn mempool_bertahan_setelah_restart() {
    let (_g, pool, _) = common::pool_bersih(5).await;
    siapkan(&pool).await;
    let auth = Authority::new(vec!["rs1".into()]);

    let n1 = Node::with_config("rs1", Ledger::new(pool.clone()), 5, auth.clone());
    n1.submit(tx(1, &alamat(2), 10, 1)).await.unwrap();
    assert_eq!(n1.mempool_len(), 1);
    drop(n1);

    let n2 = Node::load("rs1", Ledger::new(pool.clone()), 5, auth).await.unwrap();
    assert_eq!(n2.mempool_len(), 1, "transaksi tertunda harus dimuat dari database");
}
