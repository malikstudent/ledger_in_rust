use ledger_in_rust::auth::verify_tx;
use ledger_in_rust::signatures::{get_scheme, SignedTx};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    vectors: Vec<Vector>,
}

#[derive(Deserialize)]
struct Vector {
    scheme: String,
    private_hex: String,
    public_hex: String,
    address: String,
    receiver: String,
    amount: i64,
    nonce: u64,
    signature_hex: String,
    tx_id: String,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/patokan.json")).unwrap()
}

#[test]
fn kunci_publik_dan_alamat_cocok_dengan_patokan() {
    for v in fixture().vectors {
        let s = get_scheme(&v.scheme).unwrap();
        assert_eq!(s.public_key_from_private(&v.private_hex).unwrap(), v.public_hex, "{}", v.scheme);
        assert_eq!(s.address(&v.public_hex).unwrap(), v.address, "{}", v.scheme);
    }
}

#[test]
fn tanda_tangan_cocok_byte_per_byte_dengan_patokan() {
    for v in fixture().vectors {
        let s = get_scheme(&v.scheme).unwrap();
        let msg = ledger_in_rust::auth::signing_message(&v.address, &v.receiver, v.amount, v.nonce);
        assert_eq!(s.sign(&v.private_hex, &msg).unwrap(), v.signature_hex, "{}", v.scheme);
    }
}

#[test]
fn verify_tx_menerima_transaksi_sah() {
    for v in fixture().vectors {
        let tx = SignedTx {
            tx_id: v.tx_id.clone(),
            sender: v.address.clone(),
            receiver: v.receiver.clone(),
            amount: v.amount,
            nonce: v.nonce,
            scheme: v.scheme.clone(),
            public_key: v.public_hex.clone(),
            signature: v.signature_hex.clone(),
        };
        verify_tx(&tx).expect("transaksi patokan harus lolos");
    }
}

#[test]
fn verify_tx_tolak_pesan_yang_diubah() {
    let v = &fixture().vectors[0];
    let tx = SignedTx {
        tx_id: v.tx_id.clone(),
        sender: v.address.clone(),
        receiver: v.receiver.clone(),
        amount: v.amount + 1,
        nonce: v.nonce,
        scheme: v.scheme.clone(),
        public_key: v.public_hex.clone(),
        signature: v.signature_hex.clone(),
    };
    assert!(verify_tx(&tx).is_err());
}

#[test]
fn verify_tx_urutan_alasan_sender_palsu_sebelum_tanda_tangan() {
    let v = &fixture().vectors[0];
    let tx = SignedTx {
        tx_id: v.tx_id.clone(),
        sender: "c".repeat(40),
        receiver: v.receiver.clone(),
        amount: v.amount,
        nonce: v.nonce,
        scheme: v.scheme.clone(),
        public_key: v.public_hex.clone(),
        signature: v.signature_hex.clone(),
    };
    let err = verify_tx(&tx).unwrap_err().to_string();
    assert!(err.contains("sender"), "alasan harus menyebut sender, dapat: {err}");
}

#[test]
fn secp256k1_tolak_high_s() {
    let v = fixture().vectors.into_iter().find(|v| v.scheme == "secp256k1").unwrap();
    let s = get_scheme("secp256k1").unwrap();
    let msg = ledger_in_rust::auth::signing_message(&v.address, &v.receiver, v.amount, v.nonce);
    // Ganti s dengan n - s: bentuk high-S dari tanda tangan yang sama-sama valid secara matematis.
    let high = s.with_high_s(&v.signature_hex).unwrap();
    assert!(!s.verify(&v.public_hex, &msg, &high).unwrap());
}
