use crate::hashing::{canonical_body, compute_tx_id};
use crate::signatures::{get_scheme, SigError, SignedTx};

/// Awalan domain. Mencegah tanda tangan dari konteks lain dipakai sebagai tanda tangan transaksi.
pub const DOMAIN: &[u8] = b"MINILEDGER-TX-V1|";
pub const CONFIRM_DOMAIN: &[u8] = b"MINILEDGER-TX-CONFIRM-V1|";

pub fn signing_message(sender: &str, receiver: &str, amount: i64, nonce: u64) -> Vec<u8> {
    let mut msg = DOMAIN.to_vec();
    msg.extend(canonical_body(sender, receiver, amount, nonce));
    msg
}

/// Message proving that the wallet which created a transaction approved its release.
/// The sender is included to bind the approval to one account as well as one tx.
pub fn confirmation_message(tx_id: &str, sender: &str) -> Vec<u8> {
    [CONFIRM_DOMAIN, tx_id.as_bytes(), b"|", sender.as_bytes()].concat()
}

#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    SenderBukanPemilik,
    TxIdTidakCocok,
    TandaTanganTidakValid,
    TandaTanganKonfirmasiTidakValid,
    Sig(SigError),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::SenderBukanPemilik => write!(f, "sender bukan alamat dari public_key"),
            AuthError::TxIdTidakCocok => write!(f, "tx_id tidak cocok dengan isi transaksi"),
            AuthError::TandaTanganTidakValid => write!(f, "tanda tangan tidak valid"),
            AuthError::TandaTanganKonfirmasiTidakValid => {
                write!(
                    f,
                    "tanda tangan konfirmasi tidak valid untuk wallet pengirim"
                )
            }
            AuthError::Sig(e) => write!(f, "{e}"),
        }
    }
}

impl From<SigError> for AuthError {
    fn from(e: SigError) -> Self {
        AuthError::Sig(e)
    }
}

/// Dijalankan di sisi klien (wallet). Kunci privat tidak pernah dikirim ke node.
pub fn create_signed_tx(
    scheme_name: &str,
    private_hex: &str,
    receiver: &str,
    amount: i64,
    nonce: u64,
) -> Result<SignedTx, AuthError> {
    let scheme = get_scheme(scheme_name)?;
    let public_key = scheme.public_key_from_private(private_hex)?;
    let sender = scheme.address(&public_key)?;
    let msg = signing_message(&sender, receiver, amount, nonce);
    let signature = scheme.sign(private_hex, &msg)?;
    Ok(SignedTx {
        tx_id: compute_tx_id(&sender, receiver, amount, nonce),
        sender,
        receiver: receiver.to_string(),
        amount,
        nonce,
        scheme: scheme_name.to_string(),
        public_key,
        signature,
    })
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

/// Verifies the separate wallet approval required to release a staged transaction.
pub fn verify_confirmation(tx: &SignedTx, signature: &str) -> Result<(), AuthError> {
    let scheme = get_scheme(&tx.scheme)?;
    if scheme.address(&tx.public_key)? != tx.sender {
        return Err(AuthError::SenderBukanPemilik);
    }
    let message = confirmation_message(&tx.tx_id, &tx.sender);
    if !scheme.verify(&tx.public_key, &message, signature)? {
        return Err(AuthError::TandaTanganKonfirmasiTidakValid);
    }
    Ok(())
}
