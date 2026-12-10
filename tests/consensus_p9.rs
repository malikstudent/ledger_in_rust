use ledger_in_rust::auth::create_signed_tx;
use ledger_in_rust::chain::{Chain, ChainError};
use ledger_in_rust::consensus::Authority;
use ledger_in_rust::signatures::SignedTx;

fn kunci(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

fn tx(seed: u8, nonce: u64) -> SignedTx {
    create_signed_tx("ed25519", &kunci(seed), &"f".repeat(40), 1, nonce).unwrap()
}

fn validators() -> Authority {
    Authority::new(vec!["rs1".into(), "rs2".into(), "rs3".into()])
}

#[test]
fn giliran_mengikuti_indeks_blok() {
    let a = validators();
    assert_eq!(a.proposer_for(1), "rs2");
    assert_eq!(a.proposer_for(2), "rs3");
    assert_eq!(a.proposer_for(3), "rs1");
    assert_eq!(a.proposer_for(4), "rs2");
}

#[test]
fn rantai_dengan_pembuat_sesuai_giliran_valid() {
    let a = validators();
    let mut c = Chain::new();
    c.append_by("rs2", vec![tx(1, 1)]);
    c.append_by("rs3", vec![tx(1, 2)]);
    assert!(c.validate_with(&a).is_ok());
}

#[test]
fn blok_dari_validator_tidak_berhak_ditolak() {
    let a = validators();
    let mut c = Chain::new();
    // Index 1 giliran rs2, tetapi dibuat oleh rs3.
    c.append_by("rs3", vec![tx(1, 1)]);
    assert_eq!(
        c.validate_with(&a),
        Err(ChainError::PembuatTidakBerhak { index: 1, pembuat: "rs3".into() })
    );
}

#[test]
fn mengubah_pembuat_terdeteksi_lewat_hash() {
    let a = validators();
    let mut c = Chain::new();
    c.append_by("rs2", vec![tx(1, 1)]);
    let mut blocks = c.blocks().to_vec();
    blocks[1].proposer = "rs3".into();
    let rusak = Chain::from_blocks(blocks);
    assert_eq!(rusak.validate_with(&a), Err(ChainError::HashTidakCocok { index: 1 }));
}

#[test]
fn fork_pada_index_sama_dipilih_deterministik() {
    let mut x = Chain::new();
    let mut y = Chain::new();
    x.append_by("rs1", vec![tx(1, 1)]);
    y.append_by("rs1", vec![tx(2, 1)]);

    let pilih_xy = Authority::pilih_fork(&x, &y);
    let pilih_yx = Authority::pilih_fork(&y, &x);
    assert_eq!(pilih_xy, pilih_yx, "urutan argumen tidak boleh mengubah pilihan");
}

#[test]
fn finality_blok_lokal_tidak_diganti_rantai_sama_panjang() {
    let mut lokal = Chain::new();
    lokal.append_by("rs1", vec![tx(1, 1)]);
    let mut kandidat = Chain::new();
    kandidat.append_by("rs1", vec![tx(2, 1)]);

    assert!(!Authority::boleh_ganti(&lokal, &kandidat));
}
