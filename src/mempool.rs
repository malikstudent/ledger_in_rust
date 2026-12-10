use std::collections::BTreeMap;
use std::fmt;

use crate::auth::AuthError;
use crate::ledger::AccountState;
use crate::signatures::SignedTx;

/// Alasan transaksi ditolak sebelum masuk mempool.
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionError {
    Auth(AuthError),
    AkunTidakAda(String),
    NonceTerpakai { nonce: u64 },
    NonceGandaDiMempool { nonce: u64 },
    SaldoTersediaKurang { tersedia: i64, nominal: i64 },
    Db(String),
}

impl fmt::Display for AdmissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdmissionError::Auth(e) => write!(f, "{e}"),
            AdmissionError::AkunTidakAda(id) => write!(f, "akun '{id}' tidak ditemukan"),
            AdmissionError::NonceTerpakai { nonce } => write!(f, "nonce {nonce} sudah terpakai"),
            AdmissionError::NonceGandaDiMempool { nonce } => {
                write!(f, "nonce {nonce} sudah tertunda di mempool")
            }
            AdmissionError::SaldoTersediaKurang { tersedia, nominal } => {
                write!(f, "saldo tersedia {tersedia} kurang dari nominal {nominal}")
            }
            AdmissionError::Db(e) => write!(f, "database: {e}"),
        }
    }
}

impl From<AuthError> for AdmissionError {
    fn from(e: AuthError) -> Self {
        AdmissionError::Auth(e)
    }
}

/// Kumpulan transaksi yang menunggu. Di memori, seperti versi Python.
/// BTreeMap dipakai supaya urutan keluarnya selalu sama.
#[derive(Debug, Default)]
pub struct Mempool {
    txs: BTreeMap<String, SignedTx>,
}

impl Mempool {
    /// Admission untuk transaksi yang sudah diverifikasi dan keadaan pengirimnya sudah dibaca.
    /// Pemanggil (Node) bertanggung jawab atas verify_tx dan pembacaan database.
    /// Ok(true): masuk. Ok(false): sudah ada. Err: ditolak.
    pub fn admit(&mut self, tx: SignedTx, pengirim: AccountState) -> Result<bool, AdmissionError> {
        if self.txs.contains_key(&tx.tx_id) {
            return Ok(false);
        }

        let nonce = i64::try_from(tx.nonce).unwrap_or(i64::MAX);
        if nonce <= pengirim.nonce {
            return Err(AdmissionError::NonceTerpakai { nonce: tx.nonce });
        }

        let sudah_ada = self
            .txs
            .values()
            .any(|t| t.sender == tx.sender && t.nonce == tx.nonce);
        if sudah_ada {
            return Err(AdmissionError::NonceGandaDiMempool { nonce: tx.nonce });
        }

        // Saldo tersedia = saldo tersimpan dikurangi nominal transaksi tertunda dari pengirim yang sama.
        let tertunda: i64 = self
            .txs
            .values()
            .filter(|t| t.sender == tx.sender)
            .map(|t| t.amount)
            .sum();
        let tersedia = pengirim.saldo - tertunda;
        if tersedia < tx.amount {
            return Err(AdmissionError::SaldoTersediaKurang {
                tersedia,
                nominal: tx.amount,
            });
        }

        self.txs.insert(tx.tx_id.clone(), tx);
        Ok(true)
    }

    pub fn remove(&mut self, tx_id: &str) -> bool {
        self.txs.remove(tx_id).is_some()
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
