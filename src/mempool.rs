use std::collections::BTreeMap;
use std::fmt;

use crate::auth::AuthError;
use crate::ledger::AccountState;
use crate::signatures::SignedTx;

#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionError {
    Auth(AuthError),
    AkunTidakAda(String),
    NonceTerpakai { nonce: u64 },
    NonceGandaDiMempool { nonce: u64 },
    SaldoTersediaKurang { tersedia: i64, nominal: i64 },
    NominalTidakValid,
    TransferKeDiriSendiri,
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
            AdmissionError::NominalTidakValid => write!(f, "nominal harus lebih dari 0"),
            AdmissionError::TransferKeDiriSendiri => write!(f, "transfer ke diri sendiri"),
            AdmissionError::Db(e) => write!(f, "database: {e}"),
        }
    }
}

impl From<AuthError> for AdmissionError {
    fn from(e: AuthError) -> Self {
        AdmissionError::Auth(e)
    }
}

#[derive(Debug, Default)]
pub struct Mempool {
    txs: BTreeMap<String, SignedTx>,
}

impl Mempool {
    pub fn admit(&mut self, tx: SignedTx, pengirim: AccountState) -> Result<bool, AdmissionError> {
        if tx.amount <= 0 {
            return Err(AdmissionError::NominalTidakValid);
        }
        if tx.sender == tx.receiver {
            return Err(AdmissionError::TransferKeDiriSendiri);
        }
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

    /// Memasukkan transaksi yang sudah pernah diterima (dibaca dari database).
    /// Tidak menjalankan admission ulang, karena keadaan akun bisa sudah berubah.
    pub fn restore(&mut self, tx: SignedTx) {
        self.txs.insert(tx.tx_id.clone(), tx);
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
