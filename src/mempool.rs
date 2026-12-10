use std::collections::BTreeMap;


use crate::hashing::compute_tx_id;
use crate::tx::Tx;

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
