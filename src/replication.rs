use std::fmt;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::auth::verify_tx;
use crate::chain::{Block, Chain, ChainError};
use crate::consensus::Authority;
use crate::ledger::Ledger;
use crate::signatures::SignedTx;

#[derive(Debug, PartialEq, Eq)]
pub enum SyncError {
    Rantai(ChainError),
    Fork { index: u64 },
    Tx(String),
    Db(String),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::Rantai(e) => write!(f, "rantai tidak valid: {e}"),
            SyncError::Fork { index } => write!(f, "fork: blok {index} berbeda dengan rantai lokal"),
            SyncError::Tx(e) => write!(f, "transaksi dalam rantai gagal: {e}"),
            SyncError::Db(e) => write!(f, "database: {e}"),
        }
    }
}

impl Ledger {
    pub async fn list_accounts(&self) -> Result<Vec<(String, i64, i64)>, sqlx::Error> {
        sqlx::query_as("SELECT id, balance, nonce FROM accounts ORDER BY id")
            .fetch_all(self.pool())
            .await
    }

    /// Membalik efek satu transaksi yang sudah dieksekusi. Dipanggil dari yang terakhir
    /// dieksekusi, supaya saldo dan nonce kembali ke keadaan sebelumnya.
    pub async fn undo_tx_in(
        &self,
        db: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        tx: &SignedTx,
    ) -> Result<(), sqlx::Error> {
        let nonce = i64::try_from(tx.nonce).unwrap_or(i64::MAX);
        sqlx::query("UPDATE accounts SET balance = balance + $1, nonce = nonce - 1 WHERE id = $2")
            .bind(tx.amount)
            .bind(tx.sender.as_str())
            .execute(&mut **db)
            .await?;
        sqlx::query("UPDATE accounts SET balance = balance - $1 WHERE id = $2")
            .bind(tx.amount)
            .bind(tx.receiver.as_str())
            .execute(&mut **db)
            .await?;
        sqlx::query("DELETE FROM executed_txs WHERE sender = $1 AND nonce = $2")
            .bind(tx.sender.as_str())
            .bind(nonce)
            .execute(&mut **db)
            .await?;
        Ok(())
    }
}

#[derive(Serialize)]
struct AccountRow {
    id: String,
    balance: i64,
    nonce: i64,
}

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

/// Memvalidasi rantai kandidat. Tidak menyentuh ledger dan tidak memeriksa pending;
/// pending dibatalkan oleh pemanggil.
/// Ok(None): kandidat tidak lebih panjang (finality).
pub fn sinkronkan(
    auth: &Authority,
    local: &Chain,
    blocks: Vec<Block>,
) -> Result<Option<Chain>, SyncError> {
    let cand = Chain::from_blocks(blocks);
    cand.validate_with(auth).map_err(SyncError::Rantai)?;

    if !Authority::boleh_ganti(local, &cand) {
        return Ok(None);
    }
    for i in 0..local.len() {
        if cand.blocks()[i].hash != local.blocks()[i].hash {
            return Err(SyncError::Fork { index: i as u64 });
        }
    }
    for b in &cand.blocks()[local.len()..] {
        for tx in &b.txs {
            verify_tx(tx).map_err(|e| SyncError::Tx(e.to_string()))?;
        }
    }
    Ok(Some(cand))
}
