use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::signatures::SignedTx;

/// 64 karakter nol sebagai previous_hash blok genesis.
pub const GENESIS_PREV_HASH: &str = concat!(
    "00000000", "00000000", "00000000", "00000000",
    "00000000", "00000000", "00000000", "00000000"
);

const TIME_BASE: u64 = 1_700_000_000;
const BLOCK_SECONDS: u64 = 60;

/// Timestamp deterministik dari index. Tidak disimpan dan tidak di-hash.
pub fn timestamp_of(index: u64) -> u64 {
    TIME_BASE + index * BLOCK_SECONDS
}

/// Urutan field alfabetis, sehingga JSON yang di-hash selalu sama.
#[derive(Serialize)]
struct HashInput<'a> {
    index: u64,
    previous_hash: &'a str,
    txs: &'a [SignedTx],
}

fn compute_hash(index: u64, previous_hash: &str, txs: &[SignedTx]) -> String {
    let bytes = serde_json::to_vec(&HashInput { index, previous_hash, txs })
        .expect("serialisasi blok tidak mungkin gagal");
    hex::encode(Sha256::digest(bytes))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub index: u64,
    pub previous_hash: String,
    pub txs: Vec<SignedTx>,
    pub hash: String,
}

impl Block {
    fn new(index: u64, previous_hash: String, txs: Vec<SignedTx>) -> Self {
        let hash = compute_hash(index, &previous_hash, &txs);
        Block { index, previous_hash, txs, hash }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChainError {
    PrevHashTidakCocok { index: u64 },
    HashTidakCocok { index: u64 },
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChainError::PrevHashTidakCocok { index } => {
                write!(f, "previous_hash blok {index} tidak cocok")
            }
            ChainError::HashTidakCocok { index } => {
                write!(f, "hash blok {index} tidak cocok dengan isinya")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chain {
    blocks: Vec<Block>,
}

impl Chain {
    pub fn new() -> Self {
        Chain {
            blocks: vec![Block::new(0, GENESIS_PREV_HASH.to_string(), vec![])],
        }
    }

    pub fn from_blocks(blocks: Vec<Block>) -> Self {
        Chain { blocks }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Menambahkan blok baru yang terhubung ke blok terakhir.
    pub fn append(&mut self, txs: Vec<SignedTx>) {
        let last = self.blocks.last().expect("rantai selalu punya genesis");
        let index = last.index + 1;
        let prev = last.hash.clone();
        self.blocks.push(Block::new(index, prev, txs));
    }

    /// Memeriksa tautan previous_hash dulu, lalu hash setiap blok terhadap isinya.
    pub fn validate(&self) -> Result<(), ChainError> {
        for (i, b) in self.blocks.iter().enumerate() {
            let tautan_benar = if i == 0 {
                b.previous_hash == GENESIS_PREV_HASH
            } else {
                b.previous_hash == self.blocks[i - 1].hash
            };
            if !tautan_benar {
                return Err(ChainError::PrevHashTidakCocok { index: b.index });
            }
            if b.hash != compute_hash(b.index, &b.previous_hash, &b.txs) {
                return Err(ChainError::HashTidakCocok { index: b.index });
            }
        }
        Ok(())
    }
}

impl Default for Chain {
    fn default() -> Self {
        Self::new()
    }
}
