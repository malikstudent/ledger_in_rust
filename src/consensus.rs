use crate::chain::Chain;

/// Proof of Authority dengan giliran tetap. Daftar validator menentukan giliran.
/// Blok dengan index i dibuat oleh validators[i % len]. Genesis (index 0) tidak punya pembuat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authority {
    validators: Vec<String>,
}

impl Authority {
    pub fn new(validators: Vec<String>) -> Self {
        assert!(!validators.is_empty(), "minimal satu validator");
        Authority { validators }
    }

    /// Dari environment VALIDATORS, misalnya "rs1,rs2,rs3".
    pub fn from_env_str(raw: &str) -> Self {
        let list: Vec<String> = raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Self::new(list)
    }

    pub fn validators(&self) -> &[String] {
        &self.validators
    }

    /// Validator yang berhak membuat blok dengan index tertentu.
    pub fn proposer_for(&self, index: u64) -> &str {
        let i = (index % self.validators.len() as u64) as usize;
        &self.validators[i]
    }

    /// Dari dua rantai yang sama-sama valid dan sama panjang, pilih satu secara deterministik.
    /// Aturan: tip (hash blok terakhir) yang lebih kecil menang. Urutan argumen tidak mengubah hasil.
    pub fn pilih_fork<'a>(a: &'a Chain, b: &'a Chain) -> &'a Chain {
        let tip_a = a.blocks().last().map(|x| x.hash.as_str()).unwrap_or("");
        let tip_b = b.blocks().last().map(|x| x.hash.as_str()).unwrap_or("");
        if tip_a <= tip_b { a } else { b }
    }

    /// Finality sederhana: rantai kandidat hanya menggantikan rantai lokal jika lebih panjang.
    /// Rantai sama panjang tidak pernah menggantikan blok lokal yang sudah diterima.
    pub fn boleh_ganti(lokal: &Chain, kandidat: &Chain) -> bool {
        kandidat.len() > lokal.len()
    }
}
