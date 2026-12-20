use crate::db::SqliteDatabase;
use crate::error::StorageError;
use async_trait::async_trait;
use mail_application::{AccountRepository, AppResult};
use mail_domain::{Account, AccountId, Provider};
use rusqlite::{params, OptionalExtension};

pub struct SqliteAccountRepository {
    db: SqliteDatabase,
}

impl SqliteAccountRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db }
    }
}

#[async_trait]
impl AccountRepository for SqliteAccountRepository {
    async fn upsert(&self, account: &Account) -> AppResult<Account> {
        let acc = account.clone();
        self.db
            .run(move |conn| {
                conn.execute(
                    "INSERT INTO accounts (id, email, provider, created_at_ms, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(email) DO UPDATE SET
                        provider = excluded.provider,
                        updated_at_ms = excluded.updated_at_ms",
                    params![
                        acc.id.as_str(),
                        acc.email,
                        acc.provider.as_str(),
                        acc.created_at_ms,
                        acc.updated_at_ms
                    ],
                )?;
                let row = conn.query_row(
                    "SELECT id, email, provider, created_at_ms, updated_at_ms
                     FROM accounts WHERE email = ?1",
                    params![acc.email],
                    map_account_row,
                )?;
                Ok(row)
            })
            .await
            .map_err(Into::into)
    }

    async fn get_by_id(&self, id: &AccountId) -> AppResult<Option<Account>> {
        let id_str = id.as_str().to_string();
        self.db
            .run(move |conn| {
                let row = conn
                    .query_row(
                        "SELECT id, email, provider, created_at_ms, updated_at_ms
                         FROM accounts WHERE id = ?1",
                        params![id_str],
                        map_account_row,
                    )
                    .optional()?;
                Ok(row)
            })
            .await
            .map_err(Into::into)
    }

    async fn get_by_email(&self, email: &str) -> AppResult<Option<Account>> {
        let normalized = email.trim().to_lowercase();
        self.db
            .run(move |conn| {
                let row = conn
                    .query_row(
                        "SELECT id, email, provider, created_at_ms, updated_at_ms
                         FROM accounts WHERE email = ?1",
                        params![normalized],
                        map_account_row,
                    )
                    .optional()?;
                Ok(row)
            })
            .await
            .map_err(Into::into)
    }

    async fn list(&self) -> AppResult<Vec<Account>> {
        self.db
            .run(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, email, provider, created_at_ms, updated_at_ms
                     FROM accounts ORDER BY created_at_ms ASC, id ASC",
                )?;
                let rows = stmt.query_map([], map_account_row)?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row?);
                }
                Ok(out)
            })
            .await
            .map_err(Into::into)
    }

    async fn delete(&self, id: &AccountId) -> AppResult<()> {
        let id_str = id.as_str().to_string();
        self.db
            .run(move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "DELETE FROM messages_fts WHERE rowid IN (SELECT rowid FROM messages WHERE account_id = ?1)",
                    params![id_str],
                )?;
                tx.execute("DELETE FROM accounts WHERE id = ?1", params![id_str])?;
                tx.commit()?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }
}

fn map_account_row(row: &rusqlite::Row<'_>) -> Result<Account, rusqlite::Error> {
    let id_str: String = row.get(0)?;
    let email: String = row.get(1)?;
    let provider_str: String = row.get(2)?;
    let created_at_ms: i64 = row.get(3)?;
    let updated_at_ms: i64 = row.get(4)?;

    let id = AccountId::new(id_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let provider = Provider::from_db_str(&provider_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(Account {
        id,
        email,
        provider,
        created_at_ms,
        updated_at_ms,
    })
}

#[allow(dead_code)]
fn _assert_error(_: StorageError) {}
