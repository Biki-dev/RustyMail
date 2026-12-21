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
    always_rate_limit_ids: Mutex<Vec<String>>,
    list_calls: AtomicUsize,
    fetch_calls: AtomicUsize,
    full_calls: AtomicUsize,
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
        _priority: mail_application::RequestPriority,
    ) -> AppResult<MessageIdPage> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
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
        _priority: mail_application::RequestPriority,
    ) -> AppResult<FetchedMessage> {
        self.fetch_calls.fetch_add(1, Ordering::SeqCst);

        {
            if self
                .always_rate_limit_ids
                .lock()
                .unwrap()
                .iter()
                .any(|id| id == provider_message_id)
            {
                return Err(AppError::RateLimited {
                    retry_after_secs: Some(0),
                    reason: Some("rateLimitExceeded".into()),
                });
            }
        }
        {
            let mut rl = self.rate_limit_once_ids.lock().unwrap();
            if let Some(pos) = rl.iter().position(|id| id == provider_message_id) {
                rl.remove(pos);
                return Err(AppError::RateLimited {
                    retry_after_secs: Some(0),
                    reason: Some("rateLimitExceeded".into()),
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
        _priority: mail_application::RequestPriority,
    ) -> AppResult<FetchedMessage> {
        self.full_calls.fetch_add(1, Ordering::SeqCst);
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
                hydrate_after_inbox: true,
                max_retries: 2,
                base_backoff: Duration::from_millis(5),
                rate_limit_base_backoff: Duration::from_millis(5),
                rate_limit_max_backoff: Duration::from_millis(50),
                max_archive_pages_per_cycle: Some(1),
                archive_page_interval: Duration::from_millis(0),
                ..Default::default()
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

#[tokio::test]
async fn metadata_first_inbox_loads_50_messages_and_hydrates_only_on_open() {
    let db = SqliteDatabase::open_in_memory().unwrap();
    let acc_id = AccountId::new("acc-50").unwrap();
    let provider = Arc::new(MockProvider::default());

    let mut inbox_ids = Vec::with_capacity(50);
    for i in 0..50 {
        let pid = format!("msg-{i:02}");
        provider.seed_msg(&pid, &format!("Subject {i}"), 10_000 + i as i64, &["INBOX"]);
        inbox_ids.push(pid);
    }
    *provider.inbox_pages.lock().unwrap() = vec![inbox_ids];

    let (service, _sync_states) = build_service(db, provider.clone());
    service
        .accounts
        .upsert(&Account::new(acc_id.clone(), "me@example.com", Provider::Gmail, 1).unwrap())
        .await
        .unwrap();

    let engine = SyncEngine::new(
        service.clone(),
        SyncConfig {
            base_backoff: Duration::from_millis(5),
            rate_limit_base_backoff: Duration::from_millis(5),
            archive_page_interval: Duration::from_millis(0),
            ..Default::default()
        },
    );

    let start_inbox = std::time::Instant::now();
    let synced = engine.sync_inbox_only(&acc_id).await.unwrap();
    let inbox_elapsed = start_inbox.elapsed();

    assert_eq!(synced, 50);
    assert_eq!(provider.list_calls.load(Ordering::SeqCst), 1);
    assert_eq!(provider.fetch_calls.load(Ordering::SeqCst), 50);
    assert_eq!(provider.full_calls.load(Ordering::SeqCst), 0);

    // Inbox is immediately displayable from SQLite without full bodies.
    let page = service
        .list_folder(&acc_id, MailboxFolder::Inbox, 50, None)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 50);
    let first_id = page.items[0].id.clone();

    // Opening one uncached email triggers exactly 1 full-body fetch.
    let open_start = std::time::Instant::now();
    let opened = service.get_message(&acc_id, &first_id, true).await.unwrap();
    let open_elapsed = open_start.elapsed();
    assert!(opened.body.is_some());
    assert_eq!(provider.full_calls.load(Ordering::SeqCst), 1);

    // Reopening the cached email makes 0 Gmail API requests.
    let reopened = service.get_message(&acc_id, &first_id, true).await.unwrap();
    assert!(reopened.body.is_some());
    assert_eq!(provider.full_calls.load(Ordering::SeqCst), 1);

    let total_requests = provider.list_calls.load(Ordering::SeqCst)
        + provider.fetch_calls.load(Ordering::SeqCst)
        + provider.full_calls.load(Ordering::SeqCst);
    let estimated_units = provider.list_calls.load(Ordering::SeqCst) * 5
        + provider.fetch_calls.load(Ordering::SeqCst) * 20
        + provider.full_calls.load(Ordering::SeqCst) * 60;

    println!(
        "BENCHMARK_50_INBOX: requests={total_requests} (list={}, meta={}, full={}), units={estimated_units}, inbox_ms={:.2}, open_ms={:.2}",
        provider.list_calls.load(Ordering::SeqCst),
        provider.fetch_calls.load(Ordering::SeqCst),
        provider.full_calls.load(Ordering::SeqCst),
        inbox_elapsed.as_secs_f64() * 1000.0,
        open_elapsed.as_secs_f64() * 1000.0,
    );
}

#[tokio::test]
async fn checkpoint_is_preserved_when_quota_error_exhausts_retries() {
    let db = SqliteDatabase::open_in_memory().unwrap();
    let acc_id = AccountId::new("acc-cp").unwrap();
    let provider = Arc::new(MockProvider::default());
    provider.seed_msg("a1", "One", 1000, &[]);
    provider.seed_msg("a2", "Two", 900, &[]);
    provider.always_rate_limit_ids.lock().unwrap().push("a2".into());

    {
        let mut ap = provider.archive_pages.lock().unwrap();
        ap.insert(
            Some("tok-keep".into()),
            Ok(MessageIdPage {
                provider_message_ids: vec!["a1".into(), "a2".into()],
                next_page_token: Some("tok-next".into()),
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
            page_token: Some("tok-keep".into()),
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
            max_retries: 1,
            base_backoff: Duration::from_millis(5),
            rate_limit_base_backoff: Duration::from_millis(5),
            rate_limit_max_backoff: Duration::from_millis(10),
            ..Default::default()
        },
    );

    let err = engine.sync_archive_page(&acc_id).await.unwrap_err();
    assert!(err.is_rate_limited());

    let state = sync_states
        .get(&acc_id, SyncScope::Archive)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.status, SyncStatusKind::RateLimited);
    assert_eq!(state.page_token.as_deref(), Some("tok-keep"));
}

#[tokio::test]
async fn opening_unread_message_marks_it_read_in_local_db() {
    let db = SqliteDatabase::open_in_memory().unwrap();
    let acc_id = AccountId::new("acc-read").unwrap();
    let provider = Arc::new(MockProvider::default());
    provider.seed_msg("u1", "Unread Email", 5000, &["INBOX", "UNREAD"]);
    *provider.inbox_pages.lock().unwrap() = vec![vec!["u1".into()]];

    let (service, _sync_states) = build_service(db, provider);
    service
        .accounts
        .upsert(&Account::new(acc_id.clone(), "me@example.com", Provider::Gmail, 1).unwrap())
        .await
        .unwrap();

    let engine = SyncEngine::new(
        service.clone(),
        SyncConfig {
            base_backoff: Duration::from_millis(5),
            ..Default::default()
        },
    );
    engine.sync_inbox_only(&acc_id).await.unwrap();

    let before = service
        .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
        .await
        .unwrap();
    assert_eq!(before.items.len(), 1);
    assert!(!before.items[0].is_read);

    let msg_id = before.items[0].id.clone();
    let opened = service.get_message(&acc_id, &msg_id, true).await.unwrap();
    assert!(opened.summary.is_read);

    let after = service
        .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
        .await
        .unwrap();
    assert!(after.items[0].is_read);
}

#[tokio::test]
async fn auto_poll_fetches_newly_arrived_mail_without_refetching_cached() {
    let db = SqliteDatabase::open_in_memory().unwrap();
    let acc_id = AccountId::new("acc-poll").unwrap();
    let provider = Arc::new(MockProvider::default());
    provider.seed_msg("m1", "Initial Email", 1000, &["INBOX", "UNREAD"]);
    *provider.inbox_pages.lock().unwrap() = vec![vec!["m1".into()]];

    let (service, _sync_states) = build_service(db, provider.clone());
    service
        .accounts
        .upsert(&Account::new(acc_id.clone(), "me@example.com", Provider::Gmail, 1).unwrap())
        .await
        .unwrap();

    let engine = SyncEngine::new(
        service.clone(),
        SyncConfig {
            base_backoff: Duration::from_millis(5),
            ..Default::default()
        },
    );

    let initial = engine.poll_new_mail_once(&acc_id).await.unwrap();
    assert_eq!(initial, 1);
    assert_eq!(provider.fetch_calls.load(Ordering::SeqCst), 1);

    // Simulate a new email arriving in Gmail INBOX.
    provider.seed_msg("m2", "Freshly Received", 2000, &["INBOX", "UNREAD"]);
    *provider.inbox_pages.lock().unwrap() = vec![vec!["m2".into(), "m1".into()]];

    let mut rx = engine.subscribe();
    let new_count = engine.poll_new_mail_once(&acc_id).await.unwrap();
    assert_eq!(new_count, 1);
    // Only m2 was fetched; m1 was skipped because it is already cached!
    assert_eq!(provider.fetch_calls.load(Ordering::SeqCst), 2);

    let mut saw_messages_updated = false;
    while let Ok(ev) = rx.try_recv() {
        if let mail_application::SyncEvent::MessagesUpdated { count, .. } = ev {
            assert_eq!(count, 1);
            saw_messages_updated = true;
        }
    }
    assert!(saw_messages_updated);

    let inbox = service
        .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
        .await
        .unwrap();
    assert_eq!(inbox.items.len(), 2);
    assert_eq!(inbox.items[0].subject, "Freshly Received");
}

#[tokio::test]
async fn message_actions_and_custom_labels_persist_in_sqlite() {
    let db = SqliteDatabase::open_in_memory().unwrap();
    let acc_id = AccountId::new("acc-actions").unwrap();
    let provider = Arc::new(MockProvider::default());
    provider.seed_msg("m1", "Action Target", 5000, &["INBOX", "UNREAD"]);
    *provider.inbox_pages.lock().unwrap() = vec![vec!["m1".into()]];

    let (service, _sync_states) = build_service(db, provider);
    service
        .accounts
        .upsert(&Account::new(acc_id.clone(), "me@example.com", Provider::Gmail, 1).unwrap())
        .await
        .unwrap();

    let engine = SyncEngine::new(
        service.clone(),
        SyncConfig {
            base_backoff: Duration::from_millis(5),
            ..Default::default()
        },
    );
    engine.sync_inbox_only(&acc_id).await.unwrap();

    let inbox = service
        .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
        .await
        .unwrap();
    let msg_id = inbox.items[0].id.clone();

    // Mark read & then unread
    service.set_message_read(&acc_id, &msg_id, true).await.unwrap();
    let msg = service.get_message(&acc_id, &msg_id, false).await.unwrap();
    assert!(msg.summary.is_read);
    service.set_message_read(&acc_id, &msg_id, false).await.unwrap();
    let after_unread = service
        .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
        .await
        .unwrap();
    assert!(!after_unread.items[0].is_read);

    // Star & unstar
    service.set_message_starred(&acc_id, &msg_id, true).await.unwrap();
    let starred = service
        .list_folder(&acc_id, MailboxFolder::Starred, 10, None)
        .await
        .unwrap();
    assert_eq!(starred.items.len(), 1);
    service.set_message_starred(&acc_id, &msg_id, false).await.unwrap();
    let starred_after = service
        .list_folder(&acc_id, MailboxFolder::Starred, 10, None)
        .await
        .unwrap();
    assert!(starred_after.items.is_empty());

    // Create labels & assign to message
    let work = service.create_label(&acc_id, "Work", Some("violet")).await.unwrap();
    let personal = service.create_label(&acc_id, "Personal", None).await.unwrap();
    assert_eq!(work.name, "Work");
    assert_eq!(personal.name, "Personal");

    let labels_list = service.list_labels(&acc_id).await.unwrap();
    assert_eq!(labels_list.len(), 2);

    let assigned = service
        .set_message_labels(&acc_id, &msg_id, vec!["Work".into(), "Work".into(), "Personal".into()])
        .await
        .unwrap();
    assert_eq!(assigned, vec!["Work", "Personal"]);

    let fetched = service.get_message(&acc_id, &msg_id, false).await.unwrap();
    assert_eq!(fetched.summary.custom_labels, vec!["Work", "Personal"]);

    // Delete "Work" label -> removed from labels table AND from message's custom_labels
    service.delete_label(&acc_id, "Work").await.unwrap();
    let remaining_labels = service.list_labels(&acc_id).await.unwrap();
    assert_eq!(remaining_labels.len(), 1);
    assert_eq!(remaining_labels[0].name, "Personal");
    let after_delete = service.get_message(&acc_id, &msg_id, false).await.unwrap();
    assert_eq!(after_delete.summary.custom_labels, vec!["Personal"]);

    // Move to Archive, then Trash, then back to Inbox
    service
        .move_message_folder(&acc_id, &msg_id, MailboxFolder::Archive)
        .await
        .unwrap();
    assert!(service
        .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        service
            .list_folder(&acc_id, MailboxFolder::Archive, 10, None)
            .await
            .unwrap()
            .items
            .len(),
        1
    );

    service
        .move_message_folder(&acc_id, &msg_id, MailboxFolder::Trash)
        .await
        .unwrap();
    assert_eq!(
        service
            .list_folder(&acc_id, MailboxFolder::Trash, 10, None)
            .await
            .unwrap()
            .items
            .len(),
        1
    );

    service
        .move_message_folder(&acc_id, &msg_id, MailboxFolder::Inbox)
        .await
        .unwrap();
    assert_eq!(
        service
            .list_folder(&acc_id, MailboxFolder::Inbox, 10, None)
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}
