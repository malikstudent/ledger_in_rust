use ledger_in_rust::hashing::{canonical_body, compute_tx_id};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    vectors: Vec<Vector>,
}

#[derive(Deserialize)]
struct Vector {
    scheme: String,
    address: String,
    receiver: String,
    amount: i64,
    nonce: u64,
    canonical: String,
    tx_id: String,
}

#[test]
fn canonical_dan_tx_id_sama_dengan_python() {
    let fx: Fixture = serde_json::from_str(include_str!("fixtures/patokan.json"))
        .expect("patokan.json harus JSON valid");

    for v in fx.vectors {
        let body = canonical_body(&v.address, &v.receiver, v.amount, v.nonce);
        assert_eq!(
            String::from_utf8(body).unwrap(),
            v.canonical,
            "canonical salah untuk {}",
            v.scheme
        );
        assert_eq!(
            compute_tx_id(&v.address, &v.receiver, v.amount, v.nonce),
            v.tx_id,
            "tx_id salah untuk {}",
            v.scheme
        );
    }
}
