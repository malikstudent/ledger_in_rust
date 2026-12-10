use ed25519_dalek::{Signer, SigningKey as EdSigningKey, Verifier, VerifyingKey as EdVerifyingKey};
use k256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use k256::ecdsa::{Signature, SigningKey, VerifyingKey};
use k256::elliptic_curve::sec1::ToEncodedPoint;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Transaksi bertanda tangan. Bentuk JSON-nya sama dengan dict di Python.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedTx {
    pub tx_id: String,
    pub sender: String,
    pub receiver: String,
    pub amount: i64,
    pub nonce: u64,
    pub scheme: String,
    pub public_key: String,
    pub signature: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SigError {
    SkemaTidakDikenal(String),
    Hex(String),
    Kunci(String),
}

impl std::fmt::Display for SigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SigError::SkemaTidakDikenal(s) => write!(f, "skema tidak dikenal: {s}"),
            SigError::Hex(e) => write!(f, "hex tidak valid: {e}"),
            SigError::Kunci(e) => write!(f, "kunci tidak valid: {e}"),
        }
    }
}

pub type SigResult<T> = Result<T, SigError>;

/// Antarmuka skema tanda tangan. Padanan `SignatureScheme` di Python.
pub trait SignatureScheme {
    fn name(&self) -> &'static str;
    fn public_key_from_private(&self, private_hex: &str) -> SigResult<String>;
    fn sign(&self, private_hex: &str, msg: &[u8]) -> SigResult<String>;
    /// Mengembalikan false untuk semua kegagalan, sama seperti Python.
    fn verify(&self, public_hex: &str, msg: &[u8], sig_hex: &str) -> SigResult<bool>;
    /// Mengubah tanda tangan menjadi bentuk high-S. Hanya dipakai tes.
    fn with_high_s(&self, sig_hex: &str) -> SigResult<String> {
        Ok(sig_hex.to_string())
    }

    /// SHA-256(nama_skema | "|" | public_key), 40 karakter hex pertama.
    /// Hash dihitung dari byte kunci, bukan dari string hex.
    fn address(&self, public_hex: &str) -> SigResult<String> {
        let pk = decode(public_hex)?;
        let mut h = Sha256::new();
        h.update(self.name().as_bytes());
        h.update(b"|");
        h.update(&pk);
        Ok(hex::encode(h.finalize())[..40].to_string())
    }
}

fn decode(s: &str) -> SigResult<Vec<u8>> {
    hex::decode(s).map_err(|e| SigError::Hex(e.to_string()))
}

fn fixed<const N: usize>(v: &[u8]) -> Option<[u8; N]> {
    v.try_into().ok()
}

/// Urutan order kurva secp256k1 (n).
const N_ORDER: [u8; 32] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE,
    0xBA, 0xAE, 0xDC, 0xE6, 0xAF, 0x48, 0xA0, 0x3B, 0xBF, 0xD2, 0x5E, 0x8C, 0xD0, 0x36, 0x41, 0x41,
];

/// Menghitung n - s dalam bilangan 256-bit big-endian.
fn n_minus(s: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut borrow = 0i16;
    for i in (0..32).rev() {
        let d = N_ORDER[i] as i16 - s[i] as i16 - borrow;
        if d < 0 {
            out[i] = (d + 256) as u8;
            borrow = 1;
        } else {
            out[i] = d as u8;
            borrow = 0;
        }
    }
    out
}

pub struct Ed25519;

impl SignatureScheme for Ed25519 {
    fn name(&self) -> &'static str {
        "ed25519"
    }

    fn public_key_from_private(&self, private_hex: &str) -> SigResult<String> {
        let seed = fixed::<32>(&decode(private_hex)?)
            .ok_or_else(|| SigError::Kunci("seed Ed25519 harus 32 byte".into()))?;
        let sk = EdSigningKey::from_bytes(&seed);
        Ok(hex::encode(sk.verifying_key().to_bytes()))
    }

    fn sign(&self, private_hex: &str, msg: &[u8]) -> SigResult<String> {
        let seed = fixed::<32>(&decode(private_hex)?)
            .ok_or_else(|| SigError::Kunci("seed Ed25519 harus 32 byte".into()))?;
        let sk = EdSigningKey::from_bytes(&seed);
        Ok(hex::encode(sk.sign(msg).to_bytes()))
    }

    fn verify(&self, public_hex: &str, msg: &[u8], sig_hex: &str) -> SigResult<bool> {
        let Ok(pk_raw) = decode(public_hex) else { return Ok(false) };
        let Some(pk) = fixed::<32>(&pk_raw) else { return Ok(false) };
        let Ok(vk) = EdVerifyingKey::from_bytes(&pk) else { return Ok(false) };
        let Ok(sig_raw) = decode(sig_hex) else { return Ok(false) };
        let Some(sig) = fixed::<64>(&sig_raw) else { return Ok(false) };
        let sig = ed25519_dalek::Signature::from_bytes(&sig);
        Ok(vk.verify(msg, &sig).is_ok())
    }
}

pub struct Secp256k1;

fn secp_signing_key(private_hex: &str) -> SigResult<SigningKey> {
    let raw = decode(private_hex)?;
    SigningKey::from_slice(&raw).map_err(|e| SigError::Kunci(e.to_string()))
}

impl SignatureScheme for Secp256k1 {
    fn name(&self) -> &'static str {
        "secp256k1"
    }

    /// Kunci publik 64 byte, tanpa prefix 0x04.
    fn public_key_from_private(&self, private_hex: &str) -> SigResult<String> {
        let sk = secp_signing_key(private_hex)?;
        let point = sk.verifying_key().to_encoded_point(false);
        Ok(hex::encode(&point.as_bytes()[1..]))
    }

    /// RFC 6979 lewat sign_prehash, lalu dinormalkan ke low-S.
    fn sign(&self, private_hex: &str, msg: &[u8]) -> SigResult<String> {
        let sk = secp_signing_key(private_hex)?;
        let digest = Sha256::digest(msg);
        let sig: Signature = sk
            .sign_prehash(&digest)
            .map_err(|e| SigError::Kunci(e.to_string()))?;
        let sig = sig.normalize_s().unwrap_or(sig);
        Ok(hex::encode(sig.to_bytes()))
    }

    fn verify(&self, public_hex: &str, msg: &[u8], sig_hex: &str) -> SigResult<bool> {
        let Ok(sig_raw) = decode(sig_hex) else { return Ok(false) };
        let Ok(sig) = Signature::from_slice(&sig_raw) else { return Ok(false) };
        // Tolak high-S. normalize_s mengembalikan Some jika s berada di atas n/2.
        if sig.normalize_s().is_some() {
            return Ok(false);
        }
        let Ok(pk_raw) = decode(public_hex) else { return Ok(false) };
        if pk_raw.len() != 64 {
            return Ok(false);
        }
        let mut sec1 = vec![0x04];
        sec1.extend_from_slice(&pk_raw);
        let Ok(vk) = VerifyingKey::from_sec1_bytes(&sec1) else { return Ok(false) };
        let digest = Sha256::digest(msg);
        Ok(vk.verify_prehash(&digest, &sig).is_ok())
    }

    fn with_high_s(&self, sig_hex: &str) -> SigResult<String> {
        let raw = decode(sig_hex)?;
        let r = fixed::<32>(&raw[..32.min(raw.len())])
            .ok_or_else(|| SigError::Hex("signature harus 64 byte".into()))?;
        let s = fixed::<32>(raw.get(32..).unwrap_or(&[]))
            .ok_or_else(|| SigError::Hex("signature harus 64 byte".into()))?;
        Ok(format!("{}{}", hex::encode(r), hex::encode(n_minus(&s))))
    }
}

/// Memilih skema dari nama. Nama yang tidak dikenal ditolak.
pub fn get_scheme(name: &str) -> SigResult<Box<dyn SignatureScheme>> {
    match name {
        "ed25519" => Ok(Box::new(Ed25519)),
        "secp256k1" => Ok(Box::new(Secp256k1)),
        other => Err(SigError::SkemaTidakDikenal(other.to_string())),
    }
}
