use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hashing::compute_tx_id;

/// Transaksi sebagai dikirim lewat jaringan. Field sama dengan patokan Python.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tx {
    pub tx_id: String,
    pub sender: String,
    pub receiver: String,
    pub amount: i64,
    pub nonce: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AddError {
    TxIdTidakCocok,
}

/// Kumpulan transaksi yang menunggu. Disimpan di memori, seperti versi Python.
/// BTreeMap dipakai supaya urutan keluarnya selalu sama.
#[derive(Debug, Default)]
pub struct Mempool {
    txs: BTreeMap<String, Tx>,
}

impl Mempool {
    /// Mengembalikan Ok(true) jika transaksi baru masuk, Ok(false) jika sudah ada.
    /// tx_id dihitung ulang dari isi, dan ditolak jika tidak cocok.
    pub fn add(&mut self, tx: Tx) -> Result<bool, AddError> {
        let expected = compute_tx_id(&tx.sender, &tx.receiver, tx.amount, tx.nonce);
        if expected != tx.tx_id {
            return Err(AddError::TxIdTidakCocok);
        }
        if self.txs.contains_key(&tx.tx_id) {
            return Ok(false);
        }
        self.txs.insert(tx.tx_id.clone(), tx);
        Ok(true)
    }

    pub fn all(&self) -> Vec<Tx> {
        self.txs.values().cloned().collect()
    }

    pub fn ids(&self) -> Vec<String> {
        self.txs.keys().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.txs.len()
    }
}
