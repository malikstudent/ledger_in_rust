use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::consensus::Authority;
use crate::signatures::SignedTx;

pub const GENESIS_PREV_HASH: &str = concat!(
    "00000000", "00000000", "00000000", "00000000",
    "00000000", "00000000", "00000000", "00000000"
);

const TIME_BASE: u64 = 1_700_000_000;
const BLOCK_SECONDS: u64 = 60;

pub fn timestamp_of(index: u64) -> u64 {
    TIME_BASE + index * BLOCK_SECONDS
}

#[derive(Serialize)]
struct HashInput<'a> {
    index: u64,
    previous_hash: &'a str,
    proposer: &'a str,
    txs: &'a [SignedTx],
}

fn compute_hash(index: u64, previous_hash: &str, proposer: &str, txs: &[SignedTx]) -> String {
    let bytes = serde_json::to_vec(&HashInput { index, previous_hash, proposer, txs })
        .expect("serialisasi blok tidak mungkin gagal");
    hex::encode(Sha256::digest(bytes))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub index: u64,
    pub previous_hash: String,
    pub proposer: String,
    pub txs: Vec<SignedTx>,
    pub hash: String,
}

impl Block {
    fn new(index: u64, previous_hash: String, proposer: String, txs: Vec<SignedTx>) -> Self {
        let hash = compute_hash(index, &previous_hash, &proposer, &txs);
        Block { index, previous_hash, proposer, txs, hash }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainError {
    PrevHashTidakCocok { index: u64 },
    HashTidakCocok { index: u64 },
    PembuatTidakBerhak { index: u64, pembuat: String },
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
            ChainError::PembuatTidakBerhak { index, pembuat } => {
                write!(f, "blok {index} dibuat {pembuat}, bukan gilirannya")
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
            blocks: vec![Block::new(0, GENESIS_PREV_HASH.to_string(), String::new(), vec![])],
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

    pub fn append(&mut self, txs: Vec<SignedTx>) {
        self.append_by("", txs);
    }

    /// Menambahkan blok yang dibuat oleh `proposer` dan mengembalikan salinannya.
    pub fn append_by(&mut self, proposer: &str, txs: Vec<SignedTx>) -> Block {
        let last = self.blocks.last().expect("rantai selalu punya genesis");
        let index = last.index + 1;
        let prev = last.hash.clone();
        let b = Block::new(index, prev, proposer.to_string(), txs);
        self.blocks.push(b.clone());
        b
    }

    /// Rantai kandidat: rantai ini ditambah satu blok, tanpa mengubah rantai asal.
    pub fn with_block(&self, block: Block) -> Chain {
        let mut blocks = self.blocks.clone();
        blocks.push(block);
        Chain { blocks }
    }

    pub fn validate(&self) -> Result<(), ChainError> {
        self.periksa_tautan_dan_hash()
    }

    pub fn validate_with(&self, auth: &Authority) -> Result<(), ChainError> {
        self.periksa_tautan_dan_hash()?;
        for b in self.blocks.iter().skip(1) {
            let berhak = auth.proposer_for(b.index);
            if b.proposer != berhak {
                return Err(ChainError::PembuatTidakBerhak {
                    index: b.index,
                    pembuat: b.proposer.clone(),
                });
            }
        }
        Ok(())
    }

    fn periksa_tautan_dan_hash(&self) -> Result<(), ChainError> {
        for (i, b) in self.blocks.iter().enumerate() {
            let tautan_benar = if i == 0 {
                b.previous_hash == GENESIS_PREV_HASH
            } else {
                b.previous_hash == self.blocks[i - 1].hash
            };
            if !tautan_benar {
                return Err(ChainError::PrevHashTidakCocok { index: b.index });
            }
            if b.hash != compute_hash(b.index, &b.previous_hash, &b.proposer, &b.txs) {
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
