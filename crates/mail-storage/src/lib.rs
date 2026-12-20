pub mod account_repo;
pub mod db;
pub mod error;
pub mod message_repo;
pub mod migrations;
pub mod sync_repo;

pub use account_repo::SqliteAccountRepository;
pub use db::SqliteDatabase;
pub use error::StorageError;
pub use message_repo::{build_fts5_query, SqliteMessageRepository};
pub use sync_repo::SqliteSyncStateRepository;

#[cfg(test)]
mod tests {
    use super::*;
    use mail_application::{AccountRepository, MessageRepository, SyncStateRepository};
    use mail_domain::{
        Account, AccountId, BodyState, EmailAddress, FetchedMessage, MailboxFolder, Provider,
        Recipient, SyncScope, SyncState, SyncStatusKind,
    };
    use tempfile::tempdir;

    fn sample_msg(
        pid: &str,
        subject: &str,
        sender_name: Option<&str>,
        sender_email: &str,
        snippet: &str,
        internal_date_ms: i64,
        labels: &[&str],
    ) -> FetchedMessage {
        FetchedMessage {
            provider_message_id: pid.into(),
            provider_thread_id: format!("t-{pid}"),
            sender: EmailAddress::new(sender_name.map(ToOwned::to_owned), sender_email),
            recipients: vec![Recipient::to(EmailAddress::new(None, "me@example.com"))],
            subject: subject.into(),
            snippet: snippet.into(),
            internal_date_ms,
            label_ids: labels.iter().map(|s| (*s).to_string()).collect(),
            is_read: !labels.contains(&"UNREAD"),
            is_starred: labels.contains(&"STARRED"),
            attachments: vec![],
            text_body: None,
            sanitized_html_body: None,
            body_loaded: false,
        }
    }

    #[tokio::test]
    async fn fts5_virtual_table_exists_and_works() {
        let db = SqliteDatabase::open_in_memory().expect("open db");
        let count: i64 = db
            .run(|conn| {
                conn.execute(
                    "INSERT INTO messages_fts (message_id, account_id, subject, sender, snippet, body_text)
                     VALUES ('m1', 'a1', 'Rust compiler release', 'Alice', 'Cargo workspace notes', 'zero cost abstractions')",
                    [],
                )?;
                let c: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH '\"abstractions\"*'",
                    [],
                    |r| r.get(0),
                )?;
                Ok(c)
            })
            .await
            .expect("fts query");
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn migrations_reopen_and_persistence_work() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("rustymail.db");

        let account_id = AccountId::new("acc-1").expect("id");
        {
            let db = SqliteDatabase::open(&db_path).expect("open fresh db");
            let accounts = SqliteAccountRepository::new(db.clone());
            let messages = SqliteMessageRepository::new(db.clone());
            let sync = SqliteSyncStateRepository::new(db);

            let acc = Account::new(account_id.clone(), "user@example.com", Provider::Gmail, 100)
                .expect("account");
            accounts.upsert(&acc).await.expect("upsert account");

            let saved = messages
                .upsert_fetched(
                    &account_id,
                    &sample_msg(
                        "p1",
                        "Welcome to RustyMail",
                        Some("Team"),
                        "team@rustymail.dev",
                        "Local-first email",
                        1000,
                        &["INBOX", "UNREAD"],
                    ),
                    1000,
                )
                .await
                .expect("insert msg");
            messages
                .save_body(&saved.id, Some("Full body text here"), None, 1001)
                .await
                .expect("save body");

            let mut st = SyncState::initial(account_id.clone(), SyncScope::Archive, 1000);
            st.page_token = Some("page-2".into());
            st.status = SyncStatusKind::Syncing;
            sync.save(&st).await.expect("save sync");
        }

        // Reopen existing DB and verify everything persisted.
        let db = SqliteDatabase::open(&db_path).expect("reopen db");
        let accounts = SqliteAccountRepository::new(db.clone());
        let messages = SqliteMessageRepository::new(db.clone());
        let sync = SqliteSyncStateRepository::new(db);

        let loaded_acc = accounts
            .get_by_id(&account_id)
            .await
            .expect("get")
            .expect("some");
        assert_eq!(loaded_acc.email, "user@example.com");

        let page = messages
            .list_folder(&account_id, MailboxFolder::Inbox, 10, None)
            .await
            .expect("list");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].body_state, BodyState::Available);

        let full = messages
            .get_message(&account_id, &page.items[0].id)
            .await
            .expect("get msg")
            .expect("some");
        assert_eq!(
            full.body.expect("body").text_body.as_deref(),
            Some("Full body text here")
        );

        let st = sync
            .get(&account_id, SyncScope::Archive)
            .await
            .expect("get sync")
            .expect("some");
        assert_eq!(st.page_token.as_deref(), Some("page-2"));
    }

    #[tokio::test]
    async fn upsert_deduplicates_and_preserves_body_state() {
        let db = SqliteDatabase::open_in_memory().expect("db");
        let accounts = SqliteAccountRepository::new(db.clone());
        let messages = SqliteMessageRepository::new(db);
        let acc = Account::new(
            AccountId::new("a1").unwrap(),
            "a@ex.com",
            Provider::Gmail,
            1,
        )
        .unwrap();
        accounts.upsert(&acc).await.unwrap();

        let first = messages
            .upsert_fetched(
                &acc.id,
                &sample_msg(
                    "dup-1",
                    "Original",
                    Some("Alice"),
                    "alice@ex.com",
                    "snip",
                    500,
                    &["INBOX", "UNREAD"],
                ),
                500,
            )
            .await
            .unwrap();
        messages
            .save_body(&first.id, Some("Secret search token xylophone"), None, 501)
            .await
            .unwrap();

        // Metadata refresh marks message read, must NOT duplicate or wipe body_state.
        let second = messages
            .upsert_fetched(
                &acc.id,
                &sample_msg(
                    "dup-1",
                    "Updated subject",
                    Some("Alice"),
                    "alice@ex.com",
                    "new snip",
                    500,
                    &["INBOX"],
                ),
                600,
            )
            .await
            .unwrap();

        assert_eq!(first.id, second.id);
        assert!(second.is_read);
        assert_eq!(second.subject, "Updated subject");
        assert_eq!(second.body_state, BodyState::Available);
        assert_eq!(messages.count_messages(&acc.id).await.unwrap(), 1);

        // FTS5 index still finds the body text AND the updated subject.
        let (hits, _) = messages.search(&acc.id, "xylophone", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        let (hits2, _) = messages.search(&acc.id, "Updated", 10).await.unwrap();
        assert_eq!(hits2.len(), 1);
    }

    #[tokio::test]
    async fn pagination_is_stable_for_identical_timestamps_and_isolated_by_account() {
        let db = SqliteDatabase::open_in_memory().expect("db");
        let accounts = SqliteAccountRepository::new(db.clone());
        let messages = SqliteMessageRepository::new(db);

        let a1 = Account::new(
            AccountId::new("a1").unwrap(),
            "one@ex.com",
            Provider::Gmail,
            1,
        )
        .unwrap();
        let a2 = Account::new(
            AccountId::new("a2").unwrap(),
            "two@ex.com",
            Provider::Gmail,
            1,
        )
        .unwrap();
        accounts.upsert(&a1).await.unwrap();
        accounts.upsert(&a2).await.unwrap();

        for i in 0..5 {
            messages
                .upsert_fetched(
                    &a1.id,
                    &sample_msg(
                        &format!("p-{i}"),
                        &format!("Msg {i}"),
                        None,
                        "s@ex.com",
                        "sn",
                        1000,
                        &["INBOX"],
                    ),
                    1000,
                )
                .await
                .unwrap();
        }
        messages
            .upsert_fetched(
                &a2.id,
                &sample_msg("other", "Private", None, "s@ex.com", "sn", 1000, &["INBOX"]),
                1000,
            )
            .await
            .unwrap();

        let p1 = messages
            .list_folder(&a1.id, MailboxFolder::Inbox, 2, None)
            .await
            .unwrap();
        assert_eq!(p1.items.len(), 2);
        assert!(p1.has_more);

        let p2 = messages
            .list_folder(&a1.id, MailboxFolder::Inbox, 2, p1.next_cursor.as_ref())
            .await
            .unwrap();
        assert_eq!(p2.items.len(), 2);
        assert!(p2.has_more);

        let p3 = messages
            .list_folder(&a1.id, MailboxFolder::Inbox, 2, p2.next_cursor.as_ref())
            .await
            .unwrap();
        assert_eq!(p3.items.len(), 1);
        assert!(!p3.has_more);

        let mut seen: Vec<String> = p1
            .items
            .into_iter()
            .chain(p2.items)
            .chain(p3.items)
            .map(|m| m.provider_message_id)
            .collect();
        seen.sort();
        assert_eq!(seen, vec!["p-0", "p-1", "p-2", "p-3", "p-4"]);

        // Account isolation on search
        let (hits_a1, _) = messages.search(&a1.id, "Private", 10).await.unwrap();
        assert!(hits_a1.is_empty());
        let (hits_a2, _) = messages.search(&a2.id, "Private", 10).await.unwrap();
        assert_eq!(hits_a2.len(), 1);
    }

    #[test]
    fn fts5_query_builder_handles_special_characters() {
        assert_eq!(build_fts5_query("hello world"), "\"hello\"* AND \"world\"*");
        assert_eq!(
            build_fts5_query("alice@example.com"),
            "\"alice\"* AND \"example\"* AND \"com\"*"
        );
        assert_eq!(
            build_fts5_query("  \"bad:query\" -- (test) "),
            "\"bad\"* AND \"query\"* AND \"test\"*"
        );
        assert_eq!(build_fts5_query("   "), "");
    }
}
