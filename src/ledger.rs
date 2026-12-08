use sqlx::PgPool;

pub struct Ledger {
    pool: PgPool,
}

impl Ledger {
    pub fn new(pool: PgPool) -> Self {
        Ledger { pool }
    }

    pub async fn create_account(&self, _id: &str, _balance: i64) -> Result<(), sqlx::Error> {
        todo!()
    }

    pub async fn execute_transfer(
        &self,
        _from: &str,
        _to: &str,
        _amount: i64,
    ) -> Result<(), sqlx::Error> {
        todo!()
    }

    pub async fn check_invariant(&self) -> Result<(i64, i64), sqlx::Error> {
        todo!()
    }
}
