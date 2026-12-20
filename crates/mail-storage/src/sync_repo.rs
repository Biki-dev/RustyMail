use crate::db::SqliteDatabase;
use async_trait::async_trait;
use mail_application::{AppResult, SyncStateRepository};
use mail_domain::{AccountId, SyncScope, SyncState, SyncStatusKind};
use rusqlite::{params, OptionalExtension};

pub struct SqliteSyncStateRepository {
    db: SqliteDatabase,
}

impl SqliteSyncStateRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SyncStateRepository for SqliteSyncStateRepository {
    async fn get(&self, account_id: &AccountId, scope: SyncScope) -> AppResult<Option<SyncState>> {
        let acc_id = account_id.as_str().to_string();
        let scope_str = scope.as_str().to_string();
        self.db
            .run(move |conn| {
                let row = conn
                    .query_row(
                        "SELECT account_id, sync_scope, page_token, status, last_successful_sync_ms, last_error, updated_at_ms
                         FROM sync_state WHERE account_id = ?1 AND sync_scope = ?2",
                        params![acc_id, scope_str],
                        |r| {
                            let account_id_s: String = r.get(0)?;
                            let scope_s: String = r.get(1)?;
                            let page_token: Option<String> = r.get(2)?;
                            let status_s: String = r.get(3)?;
                            let last_successful_sync_ms: Option<i64> = r.get(4)?;
                            let last_error: Option<String> = r.get(5)?;
                            let updated_at_ms: i64 = r.get(6)?;

                            let account_id = AccountId::new(account_id_s).map_err(|e| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    0,
                                    rusqlite::types::Type::Text,
                                    Box::new(e),
                                )
                            })?;
                            let scope = SyncScope::from_db_str(&scope_s).map_err(|e| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    1,
                                    rusqlite::types::Type::Text,
                                    Box::new(e),
                                )
                            })?;
                            let status = SyncStatusKind::from_db_str(&status_s).map_err(|e| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    3,
                                    rusqlite::types::Type::Text,
                                    Box::new(e),
                                )
                            })?;

                            Ok(SyncState {
                                account_id,
                                scope,
                                page_token,
                                status,
                                last_successful_sync_ms,
                                last_error,
                                updated_at_ms,
                            })
                        },
                    )
                    .optional()?;
                Ok(row)
            })
            .await
            .map_err(Into::into)
    }

    async fn save(&self, state: &SyncState) -> AppResult<()> {
        let s = state.clone();
        self.db
            .run(move |conn| {
                conn.execute(
                    "INSERT INTO sync_state (
                        account_id, sync_scope, page_token, status, last_successful_sync_ms, last_error, updated_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(account_id, sync_scope) DO UPDATE SET
                        page_token = excluded.page_token,
                        status = excluded.status,
                        last_successful_sync_ms = excluded.last_successful_sync_ms,
                        last_error = excluded.last_error,
                        updated_at_ms = excluded.updated_at_ms",
                    params![
                        s.account_id.as_str(),
                        s.scope.as_str(),
                        s.page_token,
                        s.status.as_str(),
                        s.last_successful_sync_ms,
                        s.last_error,
                        s.updated_at_ms
                    ],
                )?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }
}
