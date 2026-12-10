use std::fmt;

use sqlx::PgPool;

use crate::auth::{verify_tx, AuthError};
use crate::signatures::SignedTx;

/// Error eksekusi transaksi bertanda tangan (P6).
#[derive(Debug)]
pub enum ExecError {
    Auth(AuthError),
    AkunTidakAda(String),
    TransferKeDiriSendiri,
    NominalTidakValid,
    NonceTerpakai { nonce: u64 },
    NonceTidakBerurutan { diharapkan: i64, diterima: u64 },
    SaldoKurang { saldo: i64, nominal: i64 },
    Db(sqlx::Error),
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecError::Auth(e) => write!(f, "{e}"),
            ExecError::AkunTidakAda(id) => write!(f, "akun '{id}' tidak ditemukan"),
            ExecError::TransferKeDiriSendiri => write!(f, "transfer ke diri sendiri"),
            ExecError::NominalTidakValid => write!(f, "nominal harus lebih dari 0"),
            ExecError::NonceTerpakai { nonce } => write!(f, "nonce {nonce} sudah terpakai"),
            ExecError::NonceTidakBerurutan { diharapkan, diterima } => {
                write!(f, "nonce harus {diharapkan}, dapat {diterima}")
            }
            ExecError::SaldoKurang { saldo, nominal } => {
                write!(f, "saldo {saldo} kurang dari nominal {nominal}")
            }
            ExecError::Db(e) => write!(f, "database: {e}"),
        }
    }
}

impl From<AuthError> for ExecError {
    fn from(e: AuthError) -> Self {
        ExecError::Auth(e)
    }
}

impl From<sqlx::Error> for ExecError {
    fn from(e: sqlx::Error) -> Self {
        ExecError::Db(e)
    }
}

/// Keadaan akun untuk admission dan processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountState {
    pub saldo: i64,
    pub nonce: i64,
}

pub struct Ledger {
    pool: PgPool,
}

impl Ledger {
    pub fn new(pool: PgPool) -> Self {
        Ledger { pool }
    }

    /// Membuat akun dengan saldo awal (genesis). Saldo awal dicatat sebagai minting.
    pub async fn create_account(&self, id: &str, balance: i64) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;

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

    pub async fn get_balance(&self, id: &str) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar::<_, i64>("SELECT balance FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn get_nonce(&self, id: &str) -> Result<Option<i64>, sqlx::Error> {
        sqlx::query_scalar::<_, i64>("SELECT nonce FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }

    /// Transfer tanpa tanda tangan, dipakai tes P1 dan P2.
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

        let ids = vec![from.to_string(), to.to_string()];
        let locked: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM accounts WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(ids)
        .fetch_all(&mut *tx)
        .await?;

        if locked.len() != 2 {
            return Err(sqlx::Error::RowNotFound);
        }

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

    /// Eksekusi transaksi bertanda tangan, atomik (padanan execute_tx di Python).
    /// Urutan: verifikasi tanda tangan, kunci baris, cek nonce, cek saldo, lalu ubah.
    pub async fn execute_tx(&self, tx: &SignedTx) -> Result<(), ExecError> {
        verify_tx(tx)?;

        if tx.sender == tx.receiver {
            return Err(ExecError::TransferKeDiriSendiri);
        }
        if tx.amount <= 0 {
            return Err(ExecError::NominalTidakValid);
        }

        let mut db = self.pool.begin().await?;

        // Kunci kedua baris dalam urutan id yang sama, supaya tidak deadlock.
        let rows: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT id, balance, nonce FROM accounts WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(vec![tx.sender.clone(), tx.receiver.clone()])
        .fetch_all(&mut *db)
        .await?;

        if !rows.iter().any(|r| r.0 == tx.receiver) {
            return Err(ExecError::AkunTidakAda(tx.receiver.clone()));
        }
        let (_, saldo, nonce) = rows
            .iter()
            .find(|r| r.0 == tx.sender)
            .cloned()
            .ok_or_else(|| ExecError::AkunTidakAda(tx.sender.clone()))?;

        let diterima = i64::try_from(tx.nonce).unwrap_or(i64::MAX);
        if diterima <= nonce {
            return Err(ExecError::NonceTerpakai { nonce: tx.nonce });
        }
        if diterima != nonce + 1 {
            return Err(ExecError::NonceTidakBerurutan {
                diharapkan: nonce + 1,
                diterima: tx.nonce,
            });
        }
        if saldo < tx.amount {
            return Err(ExecError::SaldoKurang { saldo, nominal: tx.amount });
        }

        sqlx::query("UPDATE accounts SET balance = balance - $1, nonce = nonce + 1 WHERE id = $2")
            .bind(tx.amount)
            .bind(tx.sender.as_str())
            .execute(&mut *db)
            .await?;

        sqlx::query("UPDATE accounts SET balance = balance + $1 WHERE id = $2")
            .bind(tx.amount)
            .bind(tx.receiver.as_str())
            .execute(&mut *db)
            .await?;

        sqlx::query("INSERT INTO executed_txs (sender, nonce, tx_id) VALUES ($1, $2, $3)")
            .bind(tx.sender.as_str())
            .bind(diterima)
            .bind(tx.tx_id.as_str())
            .execute(&mut *db)
            .await?;

        db.commit().await?;
        Ok(())
    }

    /// Saldo dan nonce akun dalam satu query. None jika akun tidak ada.
    pub async fn get_account(&self, id: &str) -> Result<Option<AccountState>, sqlx::Error> {
        let row: Option<(i64, i64)> =
            sqlx::query_as("SELECT balance, nonce FROM accounts WHERE id = $1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(saldo, nonce)| AccountState { saldo, nonce }))
    }

    /// Akses pool, dipakai tes untuk memodifikasi data secara langsung.
    pub fn pool(&self) -> &PgPool {
        &self.pool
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
