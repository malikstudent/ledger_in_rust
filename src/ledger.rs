use sqlx::PgPool;

pub struct Ledger {
    pool: PgPool,
}

impl Ledger {
    pub fn new(pool: PgPool) -> Self {
        Ledger { pool }
    }

    /// Membuat akun dengan saldo awal (genesis). Saldo awal dicatat sebagai minting.
    /// Saldo negatif ditolak oleh CHECK (balance >= 0) di database.
    pub async fn create_account(&self, id: &str, balance: i64) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;

        // Id yang sudah ada menyebabkan unique violation, lalu tx di-rollback.
        sqlx::query("INSERT INTO accounts (id, balance, nonce) VALUES ($1, $2, 0)")
            .bind(id)
            .bind(balance)
            .execute(&mut *tx)
            .await?;

        sqlx::query("UPDATE minted SET total = total + $1 WHERE id = 1")
            .bind(balance)
            .execute(&mut *tx)
            .await?;

        tx.commit().await
    }

    /// Mengembalikan saldo akun, atau None jika akun tidak ada.
    pub async fn get_balance(&self, id: &str) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar::<_, i64>("SELECT balance FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Transfer atomik: kurangi pengirim, tambah penerima, dalam satu transaksi.
    /// Error di mana pun menyebabkan rollback otomatis.
    pub async fn execute_transfer(
        &self,
        from: &str,
        to: &str,
        amount: i64,
    ) -> Result<(), sqlx::Error> {
        if from == to {
            return Err(sqlx::Error::Protocol("transfer ke diri sendiri".into()));
        }
        if amount <= 0 {
            return Err(sqlx::Error::Protocol("nominal harus lebih dari 0".into()));
        }

        let mut tx = self.pool.begin().await?;

        // Kunci kedua baris dalam urutan id yang sama, supaya tidak deadlock.
        let ids = vec![from.to_string(), to.to_string()];
        let locked: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM accounts WHERE id = ANY($1) ORDER BY id FOR UPDATE")
                .bind(ids)
                .fetch_all(&mut *tx)
                .await?;

        if locked.len() != 2 {
            return Err(sqlx::Error::RowNotFound);
        }

        // Saldo kurang: CHECK (balance >= 0) menolak, dan fungsi berhenti di sini.
        sqlx::query("UPDATE accounts SET balance = balance - $1 WHERE id = $2")
            .bind(amount)
            .bind(from)
            .execute(&mut *tx)
            .await?;

        sqlx::query("UPDATE accounts SET balance = balance + $1 WHERE id = $2")
            .bind(amount)
            .bind(to)
            .execute(&mut *tx)
            .await?;

        tx.commit().await
    }

    /// Mengembalikan (total saldo semua akun, total minted) dalam satu statement.
    pub async fn check_invariant(&self) -> Result<(i64, i64), sqlx::Error> {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT
                (SELECT COALESCE(SUM(balance), 0)::BIGINT FROM accounts),
                (SELECT total FROM minted WHERE id = 1)",
        )
        .fetch_one(&self.pool)
        .await
    }
}
