use serde::Serialize;
use sha2::{Digest, Sha256};

// Urutan field harus alfabetis, karena serde menulis JSON sesuai urutan field.
#[derive(Serialize)]
struct Body<'a> {
    amount: i64,
    nonce: u64,
    receiver: &'a str,
    sender: &'a str,
}

pub fn canonical_body(sender: &str, receiver: &str, amount: i64, nonce: u64) -> Vec<u8> {
    serde_json::to_vec(&Body {
        amount,
        nonce,
        receiver,
        sender,
    })
    .expect("serialisasi struct sederhana tidak mungkin gagal")
}

pub fn compute_tx_id(sender: &str, receiver: &str, amount: i64, nonce: u64) -> String {
    hex::encode(Sha256::digest(canonical_body(
        sender, receiver, amount, nonce,
    )))
}
