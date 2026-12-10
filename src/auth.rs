use crate::hashing::{canonical_body, compute_tx_id};
use crate::signatures::{get_scheme, SigError, SignedTx};

/// Awalan domain. Mencegah tanda tangan dari konteks lain dipakai sebagai tanda tangan transaksi.
pub const DOMAIN: &[u8] = b"MINILEDGER-TX-V1|";

pub fn signing_message(sender: &str, receiver: &str, amount: i64, nonce: u64) -> Vec<u8> {
    let mut msg = DOMAIN.to_vec();
    msg.extend(canonical_body(sender, receiver, amount, nonce));
    msg
}

#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    SenderBukanPemilik,
    TxIdTidakCocok,
    TandaTanganTidakValid,
    Sig(SigError),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::SenderBukanPemilik => write!(f, "sender bukan alamat dari public_key"),
            AuthError::TxIdTidakCocok => write!(f, "tx_id tidak cocok dengan isi transaksi"),
            AuthError::TandaTanganTidakValid => write!(f, "tanda tangan tidak valid"),
            AuthError::Sig(e) => write!(f, "{e}"),
        }
    }
}

impl From<SigError> for AuthError {
    fn from(e: SigError) -> Self {
        AuthError::Sig(e)
    }
}

/// Urutan pemeriksaan sama dengan verify_tx di Python:
/// 1. skema dikenal, 2. sender = alamat dari public_key, 3. tx_id cocok, 4. tanda tangan valid.
pub fn verify_tx(tx: &SignedTx) -> Result<(), AuthError> {
    let scheme = get_scheme(&tx.scheme)?;

    if scheme.address(&tx.public_key)? != tx.sender {
        return Err(AuthError::SenderBukanPemilik);
    }

    if compute_tx_id(&tx.sender, &tx.receiver, tx.amount, tx.nonce) != tx.tx_id {
        return Err(AuthError::TxIdTidakCocok);
    }

    let msg = signing_message(&tx.sender, &tx.receiver, tx.amount, tx.nonce);
    if !scheme.verify(&tx.public_key, &msg, &tx.signature)? {
        return Err(AuthError::TandaTanganTidakValid);
    }
    Ok(())
}
