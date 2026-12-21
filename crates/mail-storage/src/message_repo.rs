use crate::db::SqliteDatabase;
use crate::error::StorageError;
use async_trait::async_trait;
use mail_application::{AppResult, MessageRepository};
use mail_domain::{
    AccountId, AttachmentMetadata, BodyState, EmailAddress, FetchedMessage, MailboxFolder, Message,
    MessageBody, MessageId, MessageLabel, MessagePage, MessageSummary, PageCursor, Recipient,
};
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension, Row};

pub struct SqliteMessageRepository {
    db: SqliteDatabase,
}

impl SqliteMessageRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db }
    }
}

#[async_trait]
impl MessageRepository for SqliteMessageRepository {
    async fn upsert_fetched(
        &self,
        account_id: &AccountId,
        msg: &FetchedMessage,
        now_ms: i64,
    ) -> AppResult<MessageSummary> {
        let acc_id = account_id.clone();
        let fetched = msg.clone();
        self.db
            .run(move |conn| {
                let tx = conn.transaction()?;
                let id = upsert_message_tx(&tx, &acc_id, &fetched, now_ms)?;
                let summary = get_summary_conn(&tx, &acc_id, &id)?
                    .ok_or_else(|| StorageError::Sqlite(rusqlite::Error::QueryReturnedNoRows))?;
                tx.commit()?;
                Ok(summary)
            })
            .await
            .map_err(Into::into)
    }

    async fn upsert_fetched_batch(
        &self,
        account_id: &AccountId,
        msgs: &[FetchedMessage],
        now_ms: i64,
    ) -> AppResult<usize> {
        let acc_id = account_id.clone();
        let batch = msgs.to_vec();
        self.db
            .run(move |conn| {
                let tx = conn.transaction()?;
                let mut count = 0usize;
                for msg in &batch {
                    let _ = upsert_message_tx(&tx, &acc_id, msg, now_ms)?;
                    count += 1;
                }
                tx.commit()?;
                Ok(count)
            })
            .await
            .map_err(Into::into)
    }

    async fn save_body(
        &self,
        message_id: &MessageId,
        text_body: Option<&str>,
        sanitized_html_body: Option<&str>,
        now_ms: i64,
    ) -> AppResult<MessageBody> {
        let msg_id = message_id.clone();
        let text = text_body.map(ToOwned::to_owned);
        let html = sanitized_html_body.map(ToOwned::to_owned);
        self.db
            .run(move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "INSERT INTO message_bodies (message_id, text_body, sanitized_html_body, downloaded_at_ms)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(message_id) DO UPDATE SET
                        text_body = excluded.text_body,
                        sanitized_html_body = excluded.sanitized_html_body,
                        downloaded_at_ms = excluded.downloaded_at_ms",
                    params![msg_id.as_str(), text, html, now_ms],
                )?;
                tx.execute(
                    "UPDATE messages SET body_state = ?2, updated_at_ms = ?3 WHERE id = ?1",
                    params![msg_id.as_str(), BodyState::Available.as_str(), now_ms],
                )?;
                let rowid: i64 = tx.query_row(
                    "SELECT rowid FROM messages WHERE id = ?1",
                    params![msg_id.as_str()],
                    |r| r.get(0),
                )?;
                refresh_fts_for_message(&tx, rowid, true)?;
                tx.commit()?;
                Ok(MessageBody {
                    message_id: msg_id,
                    text_body: text,
                    sanitized_html_body: html,
                    downloaded_at_ms: now_ms,
                })
            })
            .await
            .map_err(Into::into)
    }

    async fn mark_body_failed(&self, message_id: &MessageId) -> AppResult<()> {
        let msg_id = message_id.as_str().to_string();
        self.db
            .run(move |conn| {
                conn.execute(
                    "UPDATE messages SET body_state = ?2 WHERE id = ?1 AND body_state != ?3",
                    params![
                        msg_id,
                        BodyState::Failed.as_str(),
                        BodyState::Available.as_str()
                    ],
                )?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }

    async fn mark_as_read(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        now_ms: i64,
    ) -> AppResult<()> {
        let acc_id = account_id.as_str().to_string();
        let msg_id = message_id.as_str().to_string();
        self.db
            .run(move |conn| {
                conn.execute(
                    "UPDATE messages
                     SET is_read = 1, updated_at_ms = ?3
                     WHERE account_id = ?1 AND id = ?2 AND is_read = 0",
                    params![acc_id, msg_id, now_ms],
                )?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }

    async fn set_message_read(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        is_read: bool,
        now_ms: i64,
    ) -> AppResult<()> {
        let acc_id = account_id.as_str().to_string();
        let msg_id = message_id.as_str().to_string();
        let val = i64::from(is_read);
        self.db
            .run(move |conn| {
                conn.execute(
                    "UPDATE messages SET is_read = ?3, updated_at_ms = ?4
                     WHERE account_id = ?1 AND id = ?2",
                    params![acc_id, msg_id, val, now_ms],
                )?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }

    async fn set_message_starred(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        is_starred: bool,
        now_ms: i64,
    ) -> AppResult<()> {
        let acc_id = account_id.as_str().to_string();
        let msg_id = message_id.as_str().to_string();
        self.db
            .run(move |conn| {
                let raw_labels: String = conn.query_row(
                    "SELECT label_ids_json FROM messages WHERE account_id = ?1 AND id = ?2",
                    params![acc_id, msg_id],
                    |r| r.get(0),
                )?;
                let mut labels: Vec<String> = serde_json::from_str(&raw_labels).unwrap_or_default();
                labels.retain(|l| l != "STARRED");
                if is_starred {
                    labels.push("STARRED".to_string());
                }
                let updated_json = serde_json::to_string(&labels).unwrap_or_else(|_| "[]".into());
                conn.execute(
                    "UPDATE messages
                     SET is_starred = ?3, label_ids_json = ?4, updated_at_ms = ?5
                     WHERE account_id = ?1 AND id = ?2",
                    params![acc_id, msg_id, i64::from(is_starred), updated_json, now_ms],
                )?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }

    async fn move_message_folder(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        target: MailboxFolder,
        now_ms: i64,
    ) -> AppResult<()> {
        let acc_id = account_id.as_str().to_string();
        let msg_id = message_id.as_str().to_string();
        self.db
            .run(move |conn| {
                let raw_labels: String = conn.query_row(
                    "SELECT label_ids_json FROM messages WHERE account_id = ?1 AND id = ?2",
                    params![acc_id, msg_id],
                    |r| r.get(0),
                )?;
                let mut labels: Vec<String> = serde_json::from_str(&raw_labels).unwrap_or_default();
                labels.retain(|l| l != "INBOX" && l != "SPAM" && l != "TRASH");
                match target {
                    MailboxFolder::Inbox => labels.push("INBOX".to_string()),
                    MailboxFolder::Spam => labels.push("SPAM".to_string()),
                    MailboxFolder::Trash => labels.push("TRASH".to_string()),
                    MailboxFolder::Archive
                    | MailboxFolder::Starred
                    | MailboxFolder::Sent
                    | MailboxFolder::Drafts => {}
                }
                let updated_json = serde_json::to_string(&labels).unwrap_or_else(|_| "[]".into());
                conn.execute(
                    "UPDATE messages
                     SET label_ids_json = ?3, updated_at_ms = ?4
                     WHERE account_id = ?1 AND id = ?2",
                    params![acc_id, msg_id, updated_json, now_ms],
                )?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }

    async fn list_labels(&self, account_id: &AccountId) -> AppResult<Vec<MessageLabel>> {
        let acc_id = account_id.clone();
        self.db
            .run(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, account_id, name, color
                     FROM labels
                     WHERE account_id = ?1
                     ORDER BY name COLLATE NOCASE ASC",
                )?;
                let rows = stmt.query_map(params![acc_id.as_str()], |row| {
                    let id: String = row.get(0)?;
                    let acc_s: String = row.get(1)?;
                    let name: String = row.get(2)?;
                    let color: String = row.get(3)?;
                    let account_id = AccountId::new(acc_s).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            1,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    })?;
                    Ok(MessageLabel {
                        id,
                        account_id,
                        name,
                        color,
                    })
                })?;
                let mut labels = Vec::new();
                for row in rows {
                    labels.push(row?);
                }
                Ok(labels)
            })
            .await
            .map_err(Into::into)
    }

    async fn create_label(
        &self,
        account_id: &AccountId,
        name: &str,
        color: &str,
        now_ms: i64,
    ) -> AppResult<MessageLabel> {
        let acc_id = account_id.clone();
        let label_name = name.trim().to_string();
        let label_color = color.trim().to_string();
        self.db
            .run(move |conn| {
                let existing: Option<(String, String, String)> = conn
                    .query_row(
                        "SELECT id, name, color FROM labels WHERE account_id = ?1 AND LOWER(name) = LOWER(?2)",
                        params![acc_id.as_str(), label_name],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                if let Some((id, name, color)) = existing {
                    return Ok(MessageLabel {
                        id,
                        account_id: acc_id,
                        name,
                        color,
                    });
                }

                let id = MessageId::generate().as_str().to_string();
                conn.execute(
                    "INSERT INTO labels (id, account_id, name, color, created_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![id, acc_id.as_str(), label_name, label_color, now_ms],
                )?;
                Ok(MessageLabel {
                    id,
                    account_id: acc_id,
                    name: label_name,
                    color: label_color,
                })
            })
            .await
            .map_err(Into::into)
    }

    async fn delete_label(
        &self,
        account_id: &AccountId,
        name: &str,
        now_ms: i64,
    ) -> AppResult<()> {
        let acc_id = account_id.as_str().to_string();
        let target_name = name.trim().to_string();
        self.db
            .run(move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "DELETE FROM labels WHERE account_id = ?1 AND LOWER(name) = LOWER(?2)",
                    params![acc_id, target_name],
                )?;

                let mut stmt = tx.prepare(
                    "SELECT id, custom_labels_json FROM messages WHERE account_id = ?1 AND custom_labels_json != '[]'",
                )?;
                let rows: Vec<(String, String)> = stmt
                    .query_map(params![acc_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                for (msg_id, raw_json) in rows {
                    let mut labels: Vec<String> = serde_json::from_str(&raw_json).unwrap_or_default();
                    let orig_len = labels.len();
                    labels.retain(|l| !l.eq_ignore_ascii_case(&target_name));
                    if labels.len() != orig_len {
                        let updated_json =
                            serde_json::to_string(&labels).unwrap_or_else(|_| "[]".into());
                        tx.execute(
                            "UPDATE messages SET custom_labels_json = ?3, updated_at_ms = ?4 WHERE account_id = ?1 AND id = ?2",
                            params![acc_id, msg_id, updated_json, now_ms],
                        )?;
                    }
                }

                tx.commit()?;
                Ok(())
            })
            .await
            .map_err(Into::into)
    }

    async fn set_message_labels(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        labels: &[String],
        now_ms: i64,
    ) -> AppResult<Vec<String>> {
        let acc_id = account_id.as_str().to_string();
        let msg_id = message_id.as_str().to_string();
        let mut deduped = Vec::new();
        for raw in labels {
            let trimmed = raw.trim();
            if !trimmed.is_empty()
                && !deduped
                    .iter()
                    .any(|x: &String| x.eq_ignore_ascii_case(trimmed))
            {
                deduped.push(trimmed.to_string());
            }
        }
        self.db
            .run(move |conn| {
                let json = serde_json::to_string(&deduped).unwrap_or_else(|_| "[]".into());
                conn.execute(
                    "UPDATE messages
                     SET custom_labels_json = ?3, updated_at_ms = ?4
                     WHERE account_id = ?1 AND id = ?2",
                    params![acc_id, msg_id, json, now_ms],
                )?;
                Ok(deduped)
            })
            .await
            .map_err(Into::into)
    }

    async fn get_message(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
    ) -> AppResult<Option<Message>> {
        let acc_id = account_id.clone();
        let msg_id = message_id.clone();
        self.db
            .run(move |conn| {
                let Some(summary) = get_summary_conn(conn, &acc_id, &msg_id)? else {
                    return Ok(None);
                };
                let body = conn
                    .query_row(
                        "SELECT message_id, text_body, sanitized_html_body, downloaded_at_ms
                         FROM message_bodies WHERE message_id = ?1",
                        params![msg_id.as_str()],
                        |r| {
                            let id_s: String = r.get(0)?;
                            let id = MessageId::new(id_s).map_err(|e| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    0,
                                    rusqlite::types::Type::Text,
                                    Box::new(e),
                                )
                            })?;
                            Ok(MessageBody {
                                message_id: id,
                                text_body: r.get(1)?,
                                sanitized_html_body: r.get(2)?,
                                downloaded_at_ms: r.get(3)?,
                            })
                        },
                    )
                    .optional()?;
                Ok(Some(Message { summary, body }))
            })
            .await
            .map_err(Into::into)
    }

    async fn get_message_summary(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
    ) -> AppResult<Option<MessageSummary>> {
        let acc_id = account_id.clone();
        let msg_id = message_id.clone();
        self.db
            .run(move |conn| get_summary_conn(conn, &acc_id, &msg_id))
            .await
            .map_err(Into::into)
    }

    async fn list_folder(
        &self,
        account_id: &AccountId,
        folder: MailboxFolder,
        limit: usize,
        cursor: Option<&PageCursor>,
    ) -> AppResult<MessagePage> {
        let acc_id = account_id.as_str().to_string();
        let cur = cursor.cloned();
        let fetch_limit = limit.saturating_add(1) as i64;

        self.db
            .run(move |conn| {
                let folder_clause = folder_sql_predicate(folder);
                let mut sql = format!(
                    "SELECT m.id, m.account_id, m.provider_message_id, m.provider_thread_id,
                            m.sender_name, m.sender_email, m.recipients_json, m.subject,
                            m.snippet, m.internal_date_ms, m.label_ids_json,
                            m.is_read, m.is_starred, m.attachments_json, m.body_state, m.custom_labels_json
                     FROM messages m
                     WHERE m.account_id = ?1 AND ({folder_clause})"
                );

                let mut params_vec: Vec<Value> = vec![Value::Text(acc_id)];
                if let Some(c) = cur {
                    sql.push_str(
                        " AND (m.internal_date_ms < ?2 OR (m.internal_date_ms = ?2 AND m.id < ?3))",
                    );
                    params_vec.push(Value::Integer(c.internal_date_ms));
                    params_vec.push(Value::Text(c.id.as_str().to_string()));
                }

                sql.push_str(" ORDER BY m.internal_date_ms DESC, m.id DESC LIMIT ?");
                params_vec.push(Value::Integer(fetch_limit));

                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(params_vec), map_message_summary_row)?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }

                let has_more = items.len() > limit;
                if has_more {
                    items.truncate(limit);
                }
                let next_cursor = if has_more {
                    items.last().map(|last| PageCursor {
                        internal_date_ms: last.internal_date_ms,
                        id: last.id.clone(),
                    })
                } else {
                    None
                };

                Ok(MessagePage {
                    items,
                    next_cursor,
                    has_more,
                })
            })
            .await
            .map_err(Into::into)
    }

    async fn search(
        &self,
        account_id: &AccountId,
        query: &str,
        limit: usize,
    ) -> AppResult<(Vec<MessageSummary>, bool)> {
        let fts_query = build_fts5_query(query);
        if fts_query.is_empty() {
            return Ok((Vec::new(), false));
        }

        let acc_id = account_id.as_str().to_string();
        let fetch_limit = limit.saturating_add(1) as i64;

        self.db
            .run(move |conn| {
                // Step 1: Query FTS5 index for matching message IDs scoped to the account.
                let mut id_stmt = conn.prepare(
                    "SELECT message_id
                     FROM messages_fts
                     WHERE messages_fts MATCH ?1 AND account_id = ?2
                     ORDER BY rank
                     LIMIT ?3",
                )?;
                let ids: Vec<String> = id_stmt
                    .query_map(params![fts_query, acc_id, fetch_limit], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;

                let has_more = ids.len() > limit;
                let selected_ids: Vec<String> = ids.into_iter().take(limit).collect();
                if selected_ids.is_empty() {
                    return Ok((Vec::new(), false));
                }

                // Step 2: Load message metadata separately (keeps list queries light).
                let placeholders = std::iter::repeat_n("?", selected_ids.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT m.id, m.account_id, m.provider_message_id, m.provider_thread_id,
                            m.sender_name, m.sender_email, m.recipients_json, m.subject,
                            m.snippet, m.internal_date_ms, m.label_ids_json,
                            m.is_read, m.is_starred, m.attachments_json, m.body_state, m.custom_labels_json
                     FROM messages m
                     WHERE m.account_id = ? AND m.id IN ({placeholders})
                     ORDER BY m.internal_date_ms DESC, m.id DESC"
                );

                let mut params_vec: Vec<Value> = Vec::with_capacity(selected_ids.len() + 1);
                params_vec.push(Value::Text(acc_id));
                for id in selected_ids {
                    params_vec.push(Value::Text(id));
                }

                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(params_vec), map_message_summary_row)?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok((items, has_more))
            })
            .await
            .map_err(Into::into)
    }

    async fn existing_provider_ids(
        &self,
        account_id: &AccountId,
        provider_ids: &[String],
    ) -> AppResult<Vec<String>> {
        if provider_ids.is_empty() {
            return Ok(Vec::new());
        }
        let acc_id = account_id.as_str().to_string();
        let pids = provider_ids.to_vec();
        self.db
            .run(move |conn| {
                let placeholders = std::iter::repeat_n("?", pids.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT provider_message_id FROM messages
                     WHERE account_id = ? AND provider_message_id IN ({placeholders})"
                );
                let mut params_vec: Vec<Value> = Vec::with_capacity(pids.len() + 1);
                params_vec.push(Value::Text(acc_id));
                for pid in pids {
                    params_vec.push(Value::Text(pid));
                }
                let mut stmt = conn.prepare(&sql)?;
                let rows =
                    stmt.query_map(params_from_iter(params_vec), |r| r.get::<_, String>(0))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row?);
                }
                Ok(out)
            })
            .await
            .map_err(Into::into)
    }

    async fn messages_needing_body(
        &self,
        account_id: &AccountId,
        limit: usize,
    ) -> AppResult<Vec<MessageSummary>> {
        let acc_id = account_id.as_str().to_string();
        let lim = limit as i64;
        self.db
            .run(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT m.id, m.account_id, m.provider_message_id, m.provider_thread_id,
                            m.sender_name, m.sender_email, m.recipients_json, m.subject,
                            m.snippet, m.internal_date_ms, m.label_ids_json,
                            m.is_read, m.is_starred, m.attachments_json, m.body_state, m.custom_labels_json
                     FROM messages m
                     WHERE m.account_id = ?1 AND m.body_state IN ('missing', 'pending')
                     ORDER BY m.internal_date_ms DESC, m.id DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![acc_id, lim], map_message_summary_row)?;
                let mut items = Vec::new();
                for row in rows {
                    items.push(row?);
                }
                Ok(items)
            })
            .await
            .map_err(Into::into)
    }

    async fn count_messages(&self, account_id: &AccountId) -> AppResult<u64> {
        let acc_id = account_id.as_str().to_string();
        self.db
            .run(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM messages WHERE account_id = ?1",
                    params![acc_id],
                    |r| r.get(0),
                )?;
                Ok(count.max(0) as u64)
            })
            .await
            .map_err(Into::into)
    }

    async fn count_bodies(&self, account_id: &AccountId) -> AppResult<u64> {
        let acc_id = account_id.as_str().to_string();
        self.db
            .run(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*)
                     FROM message_bodies b
                     INNER JOIN messages m ON m.id = b.message_id
                     WHERE m.account_id = ?1",
                    params![acc_id],
                    |r| r.get(0),
                )?;
                Ok(count.max(0) as u64)
            })
            .await
            .map_err(Into::into)
    }
}

fn upsert_message_tx(
    tx: &Connection,
    account_id: &AccountId,
    msg: &FetchedMessage,
    now_ms: i64,
) -> Result<MessageId, StorageError> {
    let existing_row: Option<(String, i64)> = tx
        .query_row(
            "SELECT id, rowid FROM messages WHERE account_id = ?1 AND provider_message_id = ?2",
            params![account_id.as_str(), msg.provider_message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;

    let (id, existed_rowid) = match existing_row {
        Some((raw, rowid)) => (MessageId::new(raw)?, Some(rowid)),
        None => (MessageId::generate(), None),
    };

    let recipients_json = serde_json::to_string(&msg.recipients)?;
    let label_ids_json = serde_json::to_string(&msg.label_ids)?;
    let attachments_json = serde_json::to_string(&msg.attachments)?;
    let initial_body_state = if msg.body_loaded {
        BodyState::Available
    } else {
        BodyState::Missing
    };

    tx.execute(
        "INSERT INTO messages (
            id, account_id, provider_message_id, provider_thread_id,
            sender_name, sender_email, recipients_json, subject, snippet,
            internal_date_ms, label_ids_json, is_read, is_starred,
            attachments_json, body_state, created_at_ms, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)
         ON CONFLICT(account_id, provider_message_id) DO UPDATE SET
            provider_thread_id = excluded.provider_thread_id,
            sender_name = excluded.sender_name,
            sender_email = excluded.sender_email,
            recipients_json = excluded.recipients_json,
            subject = excluded.subject,
            snippet = excluded.snippet,
            internal_date_ms = excluded.internal_date_ms,
            label_ids_json = excluded.label_ids_json,
            is_read = excluded.is_read,
            is_starred = excluded.is_starred,
            attachments_json = CASE
                WHEN excluded.attachments_json != '[]' THEN excluded.attachments_json
                ELSE messages.attachments_json
            END,
            body_state = CASE
                WHEN messages.body_state = 'available' THEN 'available'
                ELSE excluded.body_state
            END,
            updated_at_ms = excluded.updated_at_ms",
        params![
            id.as_str(),
            account_id.as_str(),
            msg.provider_message_id,
            msg.provider_thread_id,
            msg.sender.name,
            msg.sender.email,
            recipients_json,
            msg.subject,
            msg.snippet,
            msg.internal_date_ms,
            label_ids_json,
            i64::from(msg.is_read),
            i64::from(msg.is_starred),
            attachments_json,
            initial_body_state.as_str(),
            now_ms,
        ],
    )?;

    let rowid = match existed_rowid {
        Some(rid) => rid,
        None => tx.last_insert_rowid(),
    };

    if msg.body_loaded && (msg.text_body.is_some() || msg.sanitized_html_body.is_some()) {
        tx.execute(
            "INSERT INTO message_bodies (message_id, text_body, sanitized_html_body, downloaded_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(message_id) DO UPDATE SET
                text_body = excluded.text_body,
                sanitized_html_body = excluded.sanitized_html_body,
                downloaded_at_ms = excluded.downloaded_at_ms",
            params![id.as_str(), msg.text_body, msg.sanitized_html_body, now_ms],
        )?;
    }

    refresh_fts_for_message(tx, rowid, existed_rowid.is_some())?;
    Ok(id)
}

fn refresh_fts_for_message(
    conn: &Connection,
    rowid: i64,
    existed: bool,
) -> Result<(), StorageError> {
    if existed {
        conn.execute("DELETE FROM messages_fts WHERE rowid = ?1", params![rowid])?;
    }
    conn.execute(
        "INSERT INTO messages_fts (rowid, message_id, account_id, subject, sender, snippet, body_text)
         SELECT
            m.rowid,
            m.id,
            m.account_id,
            m.subject,
            TRIM(COALESCE(m.sender_name, '') || ' ' || m.sender_email),
            m.snippet,
            COALESCE(b.text_body, '')
         FROM messages m
         LEFT JOIN message_bodies b ON b.message_id = m.id
         WHERE m.rowid = ?1",
        params![rowid],
    )?;
    Ok(())
}

fn get_summary_conn(
    conn: &Connection,
    account_id: &AccountId,
    message_id: &MessageId,
) -> Result<Option<MessageSummary>, StorageError> {
    let row = conn
        .query_row(
            "SELECT m.id, m.account_id, m.provider_message_id, m.provider_thread_id,
                    m.sender_name, m.sender_email, m.recipients_json, m.subject,
                    m.snippet, m.internal_date_ms, m.label_ids_json,
                    m.is_read, m.is_starred, m.attachments_json, m.body_state, m.custom_labels_json
             FROM messages m
             WHERE m.account_id = ?1 AND m.id = ?2",
            params![account_id.as_str(), message_id.as_str()],
            map_message_summary_row,
        )
        .optional()?;
    Ok(row)
}

fn folder_sql_predicate(folder: MailboxFolder) -> &'static str {
    match folder {
        MailboxFolder::Inbox => {
            "EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'INBOX')
             AND NOT EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value IN ('SPAM', 'TRASH'))"
        }
        MailboxFolder::Starred => {
            "m.is_starred = 1
             AND NOT EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'TRASH')"
        }
        MailboxFolder::Sent => {
            "EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'SENT')
             AND NOT EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'TRASH')"
        }
        MailboxFolder::Drafts => {
            "EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'DRAFT')
             AND NOT EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'TRASH')"
        }
        MailboxFolder::Archive => {
            "NOT EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value IN ('INBOX', 'SPAM', 'TRASH', 'DRAFT'))"
        }
        MailboxFolder::Spam => {
            "EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'SPAM')"
        }
        MailboxFolder::Trash => {
            "EXISTS (SELECT 1 FROM json_each(m.label_ids_json) WHERE value = 'TRASH')"
        }
    }
}

fn map_message_summary_row(row: &Row<'_>) -> Result<MessageSummary, rusqlite::Error> {
    let id_s: String = row.get(0)?;
    let acc_s: String = row.get(1)?;
    let provider_message_id: String = row.get(2)?;
    let provider_thread_id: String = row.get(3)?;
    let sender_name: Option<String> = row.get(4)?;
    let sender_email: String = row.get(5)?;
    let recipients_json: String = row.get(6)?;
    let subject: String = row.get(7)?;
    let snippet: String = row.get(8)?;
    let internal_date_ms: i64 = row.get(9)?;
    let label_ids_json: String = row.get(10)?;
    let is_read_i: i64 = row.get(11)?;
    let is_starred_i: i64 = row.get(12)?;
    let attachments_json: String = row.get(13)?;
    let body_state_s: String = row.get(14)?;
    let custom_labels_json: String = row.get(15)?;

    let id = MessageId::new(id_s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let account_id = AccountId::new(acc_s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let recipients: Vec<Recipient> = serde_json::from_str(&recipients_json).unwrap_or_default();
    let label_ids: Vec<String> = serde_json::from_str(&label_ids_json).unwrap_or_default();
    let custom_labels: Vec<String> =
        serde_json::from_str(&custom_labels_json).unwrap_or_default();
    let attachments: Vec<AttachmentMetadata> =
        serde_json::from_str(&attachments_json).unwrap_or_default();
    let body_state = BodyState::from_db_str(&body_state_s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(14, rusqlite::types::Type::Text, Box::new(e))
    })?;

    let has_attachments = !attachments.is_empty();

    Ok(MessageSummary {
        id,
        account_id,
        provider_message_id,
        provider_thread_id,
        sender: EmailAddress::new(sender_name, sender_email),
        recipients,
        subject,
        snippet,
        internal_date_ms,
        label_ids,
        custom_labels,
        is_read: is_read_i != 0,
        is_starred: is_starred_i != 0,
        has_attachments,
        attachments,
        body_state,
    })
}

/// Converts arbitrary user input into a safe FTS5 MATCH expression with prefix matching.
/// Splits on whitespace/punctuation so special characters (quotes, `:`, `-`, `@`) never
/// trigger FTS5 syntax errors.
pub fn build_fts5_query(raw: &str) -> String {
    let mut terms = Vec::new();
    let mut current = String::new();

    for ch in raw.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            current.push(ch);
        } else if !current.is_empty() {
            terms.push(format!("\"{}\"*", current));
            current.clear();
        }
    }
    if !current.is_empty() {
        terms.push(format!("\"{}\"*", current));
    }

    terms.join(" AND ")
}
