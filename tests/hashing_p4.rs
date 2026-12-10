use ledger_in_rust::hashing::{canonical_body, compute_tx_id};

const SENDER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RECEIVER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Jumlah bit yang berbeda antara dua tx_id hex (64 karakter = 256 bit).
fn bit_berbeda(a: &str, b: &str) -> u32 {
    let a = hex::decode(a).unwrap();
    let b = hex::decode(b).unwrap();
    a.iter().zip(b.iter()).map(|(x, y)| (x ^ y).count_ones()).sum()
}

#[test]
fn bentuk_kanonik_terurut_tanpa_spasi() {
    let body = String::from_utf8(canonical_body(SENDER, RECEIVER, 5, 1)).unwrap();
    assert_eq!(
        body,
        format!(r#"{{"amount":5,"nonce":1,"receiver":"{RECEIVER}","sender":"{SENDER}"}}"#)
    );
}

#[test]
fn tx_id_deterministik() {
    let a = compute_tx_id(SENDER, RECEIVER, 5, 1);
    let b = compute_tx_id(SENDER, RECEIVER, 5, 1);
    assert_eq!(a, b);
    assert_eq!(a.len(), 64);
}

#[test]
fn nonce_membedakan_transfer_identik() {
    // Alice kirim 5 ke bob dua kali. Tanpa nonce, dua transaksi ini akan punya tx_id sama.
    assert_ne!(compute_tx_id(SENDER, RECEIVER, 5, 1), compute_tx_id(SENDER, RECEIVER, 5, 2));
}

#[test]
fn avalanche_perubahan_kecil_mengubah_setengah_bit() {
    // amount 5 ke 6 harus mengubah sekitar separuh dari 256 bit.
    let a = compute_tx_id(SENDER, RECEIVER, 5, 1);
    let b = compute_tx_id(SENDER, RECEIVER, 6, 1);
    let diff = bit_berbeda(&a, &b);
    assert!((96..=160).contains(&diff), "hanya {diff} dari 256 bit yang berbeda");
}
