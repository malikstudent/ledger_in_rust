use serde::{Deserialize, Serialize};

/// Transaksi sebagai dikirim lewat jaringan. Field sama dengan patokan Python.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tx {
    pub tx_id: String,
    pub sender: String,
    pub receiver: String,
    pub amount: i64,
    pub nonce: u64,
}
