#![allow(clippy::unwrap_used, clippy::expect_used)]

use async_trait::async_trait;
use mail_application::{
    AppError, AppResult, ConnectedIdentity, MailProvider, MailService, MessageIdPage, SyncConfig,
    SyncEngine, SyncStateRepository,
};
use mail_domain::{
    Account, AccountId, EmailAddress, FetchedMessage, MailboxFolder, Provider, Recipient,
    SyncScope, SyncStatusKind,
};
use mail_storage::{
    SqliteAccountRepository, SqliteDatabase, SqliteMessageRepository, SqliteSyncStateRepository,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::tempdir;

#[derive(Default)]
struct MockProvider {
    inbox_pages: Mutex<Vec<Vec<String>>>,
    archive_pages: Mutex<HashMap<Option<String>, AppResult<MessageIdPage>>>,
    messages: Mutex<HashMap<String, FetchedMessage>>,
    fail_once_ids: Mutex<Vec<String>>,
    rate_limit_once_ids: Mutex<Vec<String>>,
    fetch_calls: AtomicUsize,
}

impl MockProvider {
    fn seed_msg(&self, pid: &str, subject: &str, date_ms: i64, labels: &[&str]) {
        let mut map = self.messages.lock().unwrap();
        map.insert(
            pid.into(),
            FetchedMessage {
                provider_message_id: pid.into(),
                provider_thread_id: format!("t-{pid}"),
                sender: EmailAddress::new(Some("Sender".into()), "sender@example.com"),
                recipients: vec![Recipient::to(EmailAddress::new(None, "me@example.com"))],
                subject: subject.into(),
                snippet: format!("Snippet for {subject}"),
                internal_date_ms: date_ms,
                label_ids: labels.iter().map(|s| (*s).to_string()).collect(),
                is_read: !labels.contains(&"UNREAD"),
                is_starred: labels.contains(&"STARRED"),
                attachments: vec![],
                text_body: Some(format!("Full body of {subject}")),
                sanitized_html_body: None,
                body_loaded: false,
            },
        );
    }
}

#[async_trait]
impl MailProvider for MockProvider {
    fn is_configured(&self) -> bool {
        true
    }

    async fn connect_account(&self) -> AppResult<ConnectedIdentity> {
        Ok(ConnectedIdentity {
            email: "me@example.com".into(),
        })
    }

    async fn disconnect_account(&self, _email: &str) -> AppResult<()> {
        Ok(())
    }

    async fn has_credentials(&self, _email: &str) -> AppResult<bool> {
        Ok(true)
    }

    async fn get_profile_email(&self, email: &str) -> AppResult<String> {
        Ok(email.to_string())
    }

    async fn list_message_ids(
        &self,
        _email: &str,
        label_ids: &[&str],
        _query: Option<&str>,
        _include_spam_trash: bool,
        page_token: Option<&str>,
        _max_results: u32,
    ) -> AppResult<MessageIdPage> {
        if label_ids.contains(&"INBOX") {
            let pages = self.inbox_pages.lock().unwrap();
            let ids = pages.first().cloned().unwrap_or_default();
            return Ok(MessageIdPage {
                provider_message_ids: ids,
                next_page_token: None,
            });
        }

        let key = page_token.map(ToOwned::to_owned);
        let mut archive = self.archive_pages.lock().unwrap();
        match archive.remove(&key) {
            Some(res) => res,
            None => Ok(MessageIdPage {
                provider_message_ids: vec![],
                next_page_token: None,
            }),
        }
    }

    async fn get_message_metadata(
        &self,
        _email: &str,
        provider_message_id: &str,
    ) -> AppResult<FetchedMessage> {
        self.fetch_calls.fetch_add(1, Ordering::SeqCst);

        {
            let mut rl = self.rate_limit_once_ids.lock().unwrap();
            if let Some(pos) = rl.iter().position(|id| id == provider_message_id) {
                rl.remove(pos);
                return Err(AppError::RateLimited {
                    retry_after_secs: Some(0),
                });
            }
        }
        {
            let mut fail = self.fail_once_ids.lock().unwrap();
            if let Some(pos) = fail.iter().position(|id| id == provider_message_id) {
                fail.remove(pos);
                return Err(AppError::TransientProvider("temporary 503".into()));
            }
        }

        let mut msg = self
            .messages
            .lock()
            .unwrap()
            .get(provider_message_id)
            .cloned()
            .ok_or_else(|| AppError::MessageNotFound(provider_message_id.into()))?;
        msg.body_loaded = false;
        msg.text_body = None;
        Ok(msg)
    }

    async fn get_message_full(
        &self,
        _email: &str,
        provider_message_id: &str,
    ) -> AppResult<FetchedMessage> {
        let mut msg = self
            .messages
            .lock()
            .unwrap()
            .get(provider_message_id)
            .cloned()
            .ok_or_else(|| AppError::MessageNotFound(provider_message_id.into()))?;
        msg.body_loaded = true;
        Ok(msg)
    }
}

fn build_service(
    db: SqliteDatabase,
    provider: Arc<MockProvider>,
) -> (Arc<MailService>, Arc<SqliteSyncStateRepository>) {
    let accounts = Arc::new(SqliteAccountRepository::new(db.clone()));
    let messages = Arc::new(SqliteMessageRepository::new(db.clone()));
    let sync_states = Arc::new(SqliteSyncStateRepository::new(db));
    let service = Arc::new(MailService::new(
        accounts,
        messages,
        sync_states.clone(),
        provider,
    ));
    (service, sync_states)
}

#[tokio::test]
async fn sync_processes_pages_retries_failures_and_resumes_after_restart() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("sync.db");
    let acc_id = AccountId::new("acc-sync").unwrap();

    // First run: inbox + page 1 of archive (stops after 1 archive page, persisting checkpoint).
    {
        let db = SqliteDatabase::open(&db_path).unwrap();
        let provider = Arc::new(MockProvider::default());
        provider.seed_msg("m1", "Inbox Alpha", 3000, &["INBOX", "UNREAD"]);
        provider.seed_msg("m2", "Inbox Beta", 2900, &["INBOX"]);
        provider.seed_msg("a1", "Archive One", 2000, &[]);
        provider.seed_msg("a2", "Archive Two", 1500, &[]);

        *provider.inbox_pages.lock().unwrap() = vec![vec!["m1".into(), "m2".into()]];
        {
            let mut ap = provider.archive_pages.lock().unwrap();
            ap.insert(
                None,
                Ok(MessageIdPage {
                    provider_message_ids: vec!["m1".into(), "a1".into()], // m1 already in DB (dedup!)
                    next_page_token: Some("tok-page-2".into()),
                }),
            );
        }
        provider.fail_once_ids.lock().unwrap().push("m2".into());
        provider
            .rate_limit_once_ids
            .lock()
            .unwrap()
            .push("a1".into());

        let (service, sync_states) = build_service(db, provider.clone());
        service
            .accounts
            .upsert(&Account::new(acc_id.clone(), "me@example.com", Provider::Gmail, 1).unwrap())
            .await
            .unwrap();

        let engine = SyncEngine::new(
            service.clone(),
            SyncConfig {
                concurrency: 2,
                inbox_batch_size: 50,
                archive_page_size: 2,
                body_hydration_batch: 2,
                max_retries: 2,
                base_backoff: Duration::from_millis(5),
                max_archive_pages_per_cycle: Some(1),
            },
        );

        let overview = engine.sync_account(&acc_id).await.unwrap();
        assert_eq!(overview.indexed_messages, 3); // m1, m2, a1 (m1 not duplicated!)
        assert_eq!(overview.hydrated_bodies, 3);
        assert_eq!(
            sync_states
                .get(&acc_id, SyncScope::Archive)
                .await
                .unwrap()
                .unwrap()
                .page_token
                .as_deref(),
            Some("tok-page-2")
        );
    }

    // Simulated app restart: reopen SQLite DB and resume from saved checkpoint "tok-page-2".
    {
        let db = SqliteDatabase::open(&db_path).unwrap();
        let provider = Arc::new(MockProvider::default());
        provider.seed_msg("m1", "Inbox Alpha", 3000, &["INBOX", "UNREAD"]);
        provider.seed_msg("m2", "Inbox Beta", 2900, &["INBOX"]);
        provider.seed_msg("a1", "Archive One", 2000, &[]);
        provider.seed_msg("a2", "Archive Two", 1500, &[]);

        *provider.inbox_pages.lock().unwrap() = vec![vec!["m1".into(), "m2".into()]];
        {
            let mut ap = provider.archive_pages.lock().unwrap();
            ap.insert(
                Some("tok-page-2".into()),
                Ok(MessageIdPage {
                    provider_message_ids: vec!["a1".into(), "a2".into()],
                    next_page_token: None,
                }),
            );
        }

        let (service, sync_states) = build_service(db, provider);
        let engine = SyncEngine::new(
            service.clone(),
            SyncConfig {
                base_backoff: Duration::from_millis(5),
                ..Default::default()
            },
        );

        let overview = engine.sync_account(&acc_id).await.unwrap();
        assert_eq!(overview.indexed_messages, 4);
        assert_eq!(overview.archive.status, SyncStatusKind::Completed);
        assert!(sync_states
            .get(&acc_id, SyncScope::Archive)
            .await
            .unwrap()
            .unwrap()
            .page_token
            .is_none());

        let inbox = service
            .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
            .await
            .unwrap();
        assert_eq!(inbox.items.len(), 2);

        let archive = service
            .list_folder(&acc_id, MailboxFolder::Archive, 10, None)
            .await
            .unwrap();
        assert_eq!(archive.items.len(), 2);

        let search = service
            .search_messages(&acc_id, "Archive Two", 10)
            .await
            .unwrap();
        assert_eq!(search.items.len(), 1);
        assert!(search.archive_sync_complete);
    }
}

#[tokio::test]
async fn sync_recovers_from_invalid_page_token() {
    let db = SqliteDatabase::open_in_memory().unwrap();
    let acc_id = AccountId::new("acc-tok").unwrap();
    let provider = Arc::new(MockProvider::default());
    provider.seed_msg("a1", "Recovered", 1000, &[]);
    {
        let mut ap = provider.archive_pages.lock().unwrap();
        ap.insert(Some("stale".into()), Err(AppError::InvalidPageToken));
        ap.insert(
            None,
            Ok(MessageIdPage {
                provider_message_ids: vec!["a1".into()],
                next_page_token: None,
            }),
        );
    }

    let (service, sync_states) = build_service(db, provider);
    service
        .accounts
        .upsert(&Account::new(acc_id.clone(), "me@example.com", Provider::Gmail, 1).unwrap())
        .await
        .unwrap();
    sync_states
        .save(&mail_domain::SyncState {
            account_id: acc_id.clone(),
            scope: SyncScope::Archive,
            page_token: Some("stale".into()),
            status: SyncStatusKind::Syncing,
            last_successful_sync_ms: None,
            last_error: None,
            updated_at_ms: 1,
        })
        .await
        .unwrap();

    let engine = SyncEngine::new(
        service.clone(),
        SyncConfig {
            base_backoff: Duration::from_millis(5),
            ..Default::default()
        },
    );

    // First archive call sees invalid token -> resets checkpoint to None.
    let _ = engine.sync_archive_page(&acc_id).await.unwrap();
    assert!(sync_states
        .get(&acc_id, SyncScope::Archive)
        .await
        .unwrap()
        .unwrap()
        .page_token
        .is_none());

    // Next archive call enumerates cleanly from the start.
    let _ = engine.sync_archive_page(&acc_id).await.unwrap();
    assert_eq!(service.messages.count_messages(&acc_id).await.unwrap(), 1);
}
