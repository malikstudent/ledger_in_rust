use std::fmt;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::auth::verify_tx;
use crate::chain::{Block, Chain, ChainError};
use crate::ledger::Ledger;

#[derive(Debug, PartialEq, Eq)]
pub enum SyncError {
    Rantai(ChainError),
    Fork { index: u64 },
    PendingBelumDiblok(usize),
    Tx(String),
    Db(String),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::Rantai(e) => write!(f, "rantai tidak valid: {e}"),
            SyncError::Fork { index } => write!(f, "fork: blok {index} berbeda dengan rantai lokal"),
            SyncError::PendingBelumDiblok(n) => {
                write!(f, "masih ada {n} transaksi tereksekusi yang belum membentuk blok")
            }
            SyncError::Tx(e) => write!(f, "transaksi dalam rantai gagal: {e}"),
            SyncError::Db(e) => write!(f, "database: {e}"),
        }
    }
}

impl Ledger {
    /// Semua akun, diurutkan berdasarkan id agar hasilnya sama di setiap node.
    pub async fn list_accounts(&self) -> Result<Vec<(String, i64, i64)>, sqlx::Error> {
        sqlx::query_as("SELECT id, balance, nonce FROM accounts ORDER BY id")
            .fetch_all(self.pool())
            .await
    }
}

#[derive(Serialize)]
struct AccountRow {
    id: String,
    balance: i64,
    nonce: i64,
}

/// Sidik jari keadaan: semua akun plus hash blok terakhir.
/// Dua node yang sudah konvergen menghasilkan digest yang sama.
pub async fn digest_keadaan(ledger: &Ledger, tip: &str) -> Result<String, sqlx::Error> {
    let akun: Vec<AccountRow> = ledger
        .list_accounts()
        .await?
        .into_iter()
        .map(|(id, balance, nonce)| AccountRow { id, balance, nonce })
        .collect();
    let bytes = serde_json::to_vec(&serde_json::json!({ "accounts": akun, "tip": tip }))
        .expect("serialisasi keadaan tidak mungkin gagal");
    Ok(hex::encode(Sha256::digest(bytes)))
}

/// Menerapkan rantai kandidat ke ledger lokal.
/// Mengembalikan rantai baru jika kandidat valid, lebih panjang, dan lanjutan dari rantai lokal.
/// Ok(None) jika kandidat tidak lebih panjang. Tanda tangan diperiksa sebelum ledger disentuh.
pub async fn sinkronkan(
    ledger: &Ledger,
    local: &Chain,
    pending_len: usize,
    blocks: Vec<Block>,
) -> Result<Option<Chain>, SyncError> {
    let cand = Chain::from_blocks(blocks);
    cand.validate().map_err(SyncError::Rantai)?;

    if cand.len() <= local.len() {
        return Ok(None);
    }
    if pending_len > 0 {
        return Err(SyncError::PendingBelumDiblok(pending_len));
    }
    for i in 0..local.len() {
        if cand.blocks()[i].hash != local.blocks()[i].hash {
            return Err(SyncError::Fork { index: i as u64 });
        }
    }

    let baru = &cand.blocks()[local.len()..];
    for b in baru {
        for tx in &b.txs {
            verify_tx(tx).map_err(|e| SyncError::Tx(e.to_string()))?;
        }
    }
    for b in baru {
        for tx in &b.txs {
            ledger
                .execute_tx(tx)
                .await
                .map_err(|e| SyncError::Tx(e.to_string()))?;
        }
    }
    Ok(Some(cand))
}
