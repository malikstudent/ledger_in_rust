use std::collections::BTreeMap;

use crate::auth::{verify_tx, AuthError};
use crate::signatures::SignedTx;

/// Kumpulan transaksi yang menunggu. Di memori, seperti versi Python.
/// BTreeMap dipakai supaya urutan keluarnya selalu sama.
#[derive(Debug, Default)]
pub struct Mempool {
    txs: BTreeMap<String, SignedTx>,
}

impl Mempool {
    /// Ok(true): transaksi baru masuk. Ok(false): sudah ada. Err: tidak sah.
    /// Verifikasi dilakukan lebih dulu, sehingga transaksi palsu tidak pernah tercatat.
    pub fn add(&mut self, tx: SignedTx) -> Result<bool, AuthError> {
        verify_tx(&tx)?;
        if self.txs.contains_key(&tx.tx_id) {
            return Ok(false);
        }
        self.txs.insert(tx.tx_id.clone(), tx);
        Ok(true)
    }

    pub fn all(&self) -> Vec<SignedTx> {
        self.txs.values().cloned().collect()
    }

    pub fn ids(&self) -> Vec<String> {
        self.txs.keys().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.txs.len()
    }
}
