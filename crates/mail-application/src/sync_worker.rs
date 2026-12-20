use crate::error::{AppError, AppResult};
use crate::service::{now_ms, MailService};
use mail_domain::{Account, AccountId, SyncOverview, SyncScope, SyncState, SyncStatusKind};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Semaphore};
use tracing::{debug, info, warn};

pub const DEFAULT_CONCURRENCY: usize = 4;
pub const INITIAL_INBOX_BATCH: u32 = 50;
pub const ARCHIVE_PAGE_SIZE: u32 = 50;
pub const BODY_HYDRATION_BATCH: usize = 10;

#[derive(Debug, Clone)]
pub struct SyncConfig {
    pub concurrency: usize,
    pub inbox_batch_size: u32,
    pub archive_page_size: u32,
    pub body_hydration_batch: usize,
    pub max_retries: u32,
    pub base_backoff: Duration,
    /// Upper bound on archive pages fetched per sync cycle (None = run until exhausted).
    pub max_archive_pages_per_cycle: Option<usize>,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            inbox_batch_size: INITIAL_INBOX_BATCH,
            archive_page_size: ARCHIVE_PAGE_SIZE,
            body_hydration_batch: BODY_HYDRATION_BATCH,
            max_retries: 3,
            base_backoff: Duration::from_millis(250),
            max_archive_pages_per_cycle: None,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SyncEvent {
    Progress {
        overview: Box<SyncOverview>,
    },
    MessagesUpdated {
        account_id: AccountId,
        count: usize,
    },
    BodyHydrated {
        account_id: AccountId,
        message_id: String,
    },
    Error {
        account_id: AccountId,
        message: String,
    },
    Paused {
        account_id: AccountId,
    },
    Resumed {
        account_id: AccountId,
    },
}

pub struct SyncEngine {
    service: Arc<MailService>,
    config: SyncConfig,
    paused: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    offline: Arc<AtomicBool>,
    tx: broadcast::Sender<SyncEvent>,
}

impl SyncEngine {
    pub fn new(service: Arc<MailService>, config: SyncConfig) -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            service,
            config,
            paused: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicBool::new(false)),
            offline: Arc::new(AtomicBool::new(false)),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SyncEvent> {
        self.tx.subscribe()
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }

    pub fn pause(&self, account_id: &AccountId) {
        self.paused.store(true, Ordering::Relaxed);
        let _ = self.tx.send(SyncEvent::Paused {
            account_id: account_id.clone(),
        });
    }

    pub fn resume(&self, account_id: &AccountId) {
        self.paused.store(false, Ordering::Relaxed);
        let _ = self.tx.send(SyncEvent::Resumed {
            account_id: account_id.clone(),
        });
    }

    pub async fn overview(&self, account_id: &AccountId) -> AppResult<SyncOverview> {
        self.service
            .get_sync_overview(
                account_id,
                self.is_paused(),
                self.is_offline(),
                self.is_running(),
            )
            .await
    }

    async fn emit_progress(&self, account_id: &AccountId) {
        if let Ok(overview) = self.overview(account_id).await {
            let _ = self.tx.send(SyncEvent::Progress {
                overview: Box::new(overview),
            });
        }
    }

    /// Runs a full sync cycle:
    /// 1. Fetch newest inbox messages (metadata only, bounded concurrency) and persist immediately.
    /// 2. Hydrate recent missing bodies in the background.
    /// 3. Continue resumable archive enumeration (excluding Spam & Trash).
    pub async fn sync_account(&self, account_id: &AccountId) -> AppResult<SyncOverview> {
        if self.paused.load(Ordering::Relaxed) {
            return self.overview(account_id).await;
        }
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return self.overview(account_id).await;
        }

        let result = self.run_sync_inner(account_id).await;
        self.running.store(false, Ordering::SeqCst);
        self.emit_progress(account_id).await;

        match result {
            Ok(()) => self.overview(account_id).await,
            Err(err) => {
                if err.is_offline_or_transient() {
                    self.offline.store(true, Ordering::Relaxed);
                }
                let _ = self.tx.send(SyncEvent::Error {
                    account_id: account_id.clone(),
                    message: err.to_string(),
                });
                Err(err)
            }
        }
    }

    /// Runs only the fast initial inbox metadata fetch (newest 50 INBOX messages).
    pub async fn sync_inbox_only(&self, account_id: &AccountId) -> AppResult<usize> {
        let account = self.service.get_account(account_id).await?;
        self.sync_inbox_phase(&account).await
    }

    /// Runs one step of archive enumeration using the saved pagination checkpoint.
    pub async fn sync_archive_page(&self, account_id: &AccountId) -> AppResult<Option<String>> {
        let account = self.service.get_account(account_id).await?;
        self.sync_single_archive_page(&account).await
    }

    async fn run_sync_inner(&self, account_id: &AccountId) -> AppResult<()> {
        let account = self.service.get_account(account_id).await?;
        if !self.service.provider.is_configured() {
            return Err(AppError::NotConfigured(
                "Google OAuth client ID is not configured".to_string(),
            ));
        }

        self.offline.store(false, Ordering::Relaxed);

        // Phase 1: Latest inbox messages (fast first paint)
        if !self.paused.load(Ordering::Relaxed) {
            self.sync_inbox_phase(&account).await?;
        }

        // Phase 2: Hydrate a batch of recent message bodies
        if !self.paused.load(Ordering::Relaxed) {
            let _ = self.hydrate_recent_bodies(&account).await;
        }

        // Phase 3: Resumable archive enumeration (excluding Spam & Trash)
        let mut pages_done = 0usize;
        while !self.paused.load(Ordering::Relaxed) {
            if let Some(max_pages) = self.config.max_archive_pages_per_cycle {
                if pages_done >= max_pages {
                    break;
                }
            }
            let next_token = self.sync_single_archive_page(&account).await?;
            pages_done += 1;

            // Hydrate a few bodies after each archive page for local full-text search
            if !self.paused.load(Ordering::Relaxed) {
                let _ = self.hydrate_recent_bodies(&account).await;
            }

            if next_token.is_none() {
                break;
            }
        }

        Ok(())
    }

    async fn sync_inbox_phase(&self, account: &Account) -> AppResult<usize> {
        let ts = now_ms();
        let mut state = self
            .service
            .sync_states
            .get(&account.id, SyncScope::Inbox)
            .await?
            .unwrap_or_else(|| SyncState::initial(account.id.clone(), SyncScope::Inbox, ts));
        state.status = SyncStatusKind::Syncing;
        state.last_error = None;
        state.updated_at_ms = ts;
        self.service.sync_states.save(&state).await?;
        self.emit_progress(&account.id).await;

        let list_res = self
            .retry_with_backoff(|| {
                let email = account.email.clone();
                let batch = self.config.inbox_batch_size;
                let provider = self.service.provider.clone();
                async move {
                    provider
                        .list_message_ids(&email, &["INBOX"], None, false, None, batch)
                        .await
                }
            })
            .await;

        let id_page = match list_res {
            Ok(p) => p,
            Err(err) => {
                state.status = SyncStatusKind::Error;
                state.last_error = Some(err.to_string());
                state.updated_at_ms = now_ms();
                let _ = self.service.sync_states.save(&state).await;
                return Err(err);
            }
        };

        let saved = self
            .fetch_and_persist_metadata(account, &id_page.provider_message_ids, false)
            .await?;

        let done_ts = now_ms();
        state.status = SyncStatusKind::Completed;
        state.page_token = id_page.next_page_token;
        state.last_successful_sync_ms = Some(done_ts);
        state.last_error = None;
        state.updated_at_ms = done_ts;
        self.service.sync_states.save(&state).await?;

        if saved > 0 {
            let _ = self.tx.send(SyncEvent::MessagesUpdated {
                account_id: account.id.clone(),
                count: saved,
            });
        }
        self.emit_progress(&account.id).await;
        info!(account_id = %account.id, count = saved, "Inbox metadata sync completed");
        Ok(saved)
    }

    async fn sync_single_archive_page(&self, account: &Account) -> AppResult<Option<String>> {
        let ts = now_ms();
        let mut state = self
            .service
            .sync_states
            .get(&account.id, SyncScope::Archive)
            .await?
            .unwrap_or_else(|| SyncState::initial(account.id.clone(), SyncScope::Archive, ts));

        let current_token = state.page_token.clone();
        if state.status == SyncStatusKind::Completed && current_token.is_none() {
            return Ok(None);
        }

        state.status = SyncStatusKind::Syncing;
        state.last_error = None;
        state.updated_at_ms = ts;
        self.service.sync_states.save(&state).await?;
        self.emit_progress(&account.id).await;

        let list_res = self
            .retry_with_backoff(|| {
                let email = account.email.clone();
                let token = current_token.clone();
                let page_size = self.config.archive_page_size;
                let provider = self.service.provider.clone();
                async move {
                    provider
                        .list_message_ids(
                            &email,
                            &[],
                            Some("-in:spam -in:trash"),
                            false,
                            token.as_deref(),
                            page_size,
                        )
                        .await
                }
            })
            .await;

        let id_page = match list_res {
            Ok(p) => p,
            Err(AppError::InvalidPageToken) => {
                // Safely restart archive enumeration and rely on provider ID deduplication.
                warn!(account_id = %account.id, "Archive page token expired/invalid; restarting enumeration");
                state.page_token = None;
                state.status = SyncStatusKind::Idle;
                state.last_error = None;
                state.updated_at_ms = now_ms();
                self.service.sync_states.save(&state).await?;
                return Ok(Some(String::new()));
            }
            Err(err) => {
                state.status = SyncStatusKind::Error;
                state.last_error = Some(err.to_string());
                state.updated_at_ms = now_ms();
                let _ = self.service.sync_states.save(&state).await;
                return Err(err);
            }
        };

        // For archive pages, skip messages already stored locally.
        let saved = self
            .fetch_and_persist_metadata(account, &id_page.provider_message_ids, true)
            .await?;

        let done_ts = now_ms();
        let next_token = id_page.next_page_token.clone();
        state.page_token = id_page.next_page_token;
        state.last_successful_sync_ms = Some(done_ts);
        state.last_error = None;
        state.updated_at_ms = done_ts;
        state.status = if state.page_token.is_some() {
            SyncStatusKind::Syncing
        } else {
            SyncStatusKind::Completed
        };
        self.service.sync_states.save(&state).await?;

        if saved > 0 {
            let _ = self.tx.send(SyncEvent::MessagesUpdated {
                account_id: account.id.clone(),
                count: saved,
            });
        }
        self.emit_progress(&account.id).await;
        Ok(next_token)
    }

    async fn fetch_and_persist_metadata(
        &self,
        account: &Account,
        provider_ids: &[String],
        skip_existing: bool,
    ) -> AppResult<usize> {
        if provider_ids.is_empty() {
            return Ok(0);
        }

        let ids_to_fetch: Vec<String> = if skip_existing {
            let existing: HashSet<String> = self
                .service
                .messages
                .existing_provider_ids(&account.id, provider_ids)
                .await?
                .into_iter()
                .collect();
            provider_ids
                .iter()
                .filter(|id| !existing.contains(*id))
                .cloned()
                .collect()
        } else {
            provider_ids.to_vec()
        };

        if ids_to_fetch.is_empty() {
            return Ok(0);
        }

        let semaphore = Arc::new(Semaphore::new(self.config.concurrency.max(1)));
        let mut handles = Vec::with_capacity(ids_to_fetch.len());

        for pid in ids_to_fetch {
            let sem = semaphore.clone();
            let provider = self.service.provider.clone();
            let email = account.email.clone();
            let max_retries = self.config.max_retries;
            let base_backoff = self.config.base_backoff;

            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return None;
                };
                let mut attempt = 0u32;
                loop {
                    match provider.get_message_metadata(&email, &pid).await {
                        Ok(msg) => return Some(Ok(msg)),
                        Err(err) if err.is_offline_or_transient() && attempt < max_retries => {
                            let delay = compute_backoff(base_backoff, attempt, &err);
                            attempt += 1;
                            tokio::time::sleep(delay).await;
                        }
                        Err(err) => {
                            warn!(provider_message_id = %pid, error = %err, "Skipping failed message metadata fetch");
                            return Some(Err(err));
                        }
                    }
                }
            }));
        }

        let mut fetched = Vec::new();
        let mut fatal_auth_error: Option<AppError> = None;

        for handle in handles {
            if let Ok(Some(res)) = handle.await {
                match res {
                    Ok(msg) => fetched.push(msg),
                    Err(err) if err.is_auth_error() => {
                        fatal_auth_error = Some(err);
                    }
                    Err(_) => {}
                }
            }
        }

        let saved = if !fetched.is_empty() {
            self.service
                .messages
                .upsert_fetched_batch(&account.id, &fetched, now_ms())
                .await?
        } else {
            0
        };

        if let Some(err) = fatal_auth_error {
            return Err(err);
        }

        Ok(saved)
    }

    pub async fn hydrate_recent_bodies(&self, account: &Account) -> AppResult<usize> {
        let pending = self
            .service
            .messages
            .messages_needing_body(&account.id, self.config.body_hydration_batch)
            .await?;

        if pending.is_empty() {
            return Ok(0);
        }

        let semaphore = Arc::new(Semaphore::new(self.config.concurrency.max(1)));
        let mut handles = Vec::with_capacity(pending.len());

        for summary in pending {
            let sem = semaphore.clone();
            let provider = self.service.provider.clone();
            let messages = self.service.messages.clone();
            let email = account.email.clone();
            let account_id = account.id.clone();
            let max_retries = self.config.max_retries;
            let base_backoff = self.config.base_backoff;

            handles.push(tokio::spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return None;
                };
                let mut attempt = 0u32;
                loop {
                    match provider
                        .get_message_full(&email, &summary.provider_message_id)
                        .await
                    {
                        Ok(fetched) => {
                            let ts = now_ms();
                            if messages
                                .save_body(
                                    &summary.id,
                                    fetched.text_body.as_deref(),
                                    fetched.sanitized_html_body.as_deref(),
                                    ts,
                                )
                                .await
                                .is_ok()
                            {
                                let _ = messages.upsert_fetched(&account_id, &fetched, ts).await;
                                debug!(message_id = %summary.id, "Hydrated message body");
                                return Some(summary.id.to_string());
                            }
                            return None;
                        }
                        Err(err) if err.is_offline_or_transient() && attempt < max_retries => {
                            let delay = compute_backoff(base_backoff, attempt, &err);
                            attempt += 1;
                            tokio::time::sleep(delay).await;
                        }
                        Err(err) => {
                            warn!(message_id = %summary.id, error = %err, "Failed body hydration");
                            if !err.is_offline_or_transient() {
                                let _ = messages.mark_body_failed(&summary.id).await;
                            }
                            return None;
                        }
                    }
                }
            }));
        }

        let mut hydrated = 0usize;
        for handle in handles {
            if let Ok(Some(message_id)) = handle.await {
                hydrated += 1;
                let _ = self.tx.send(SyncEvent::BodyHydrated {
                    account_id: account.id.clone(),
                    message_id,
                });
            }
        }
        Ok(hydrated)
    }

    async fn retry_with_backoff<F, Fut, T>(&self, mut op: F) -> AppResult<T>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = AppResult<T>>,
    {
        let mut attempt = 0u32;
        loop {
            match op().await {
                Ok(val) => return Ok(val),
                Err(err) if err.is_offline_or_transient() && attempt < self.config.max_retries => {
                    let delay = compute_backoff(self.config.base_backoff, attempt, &err);
                    warn!(attempt = attempt + 1, delay_ms = delay.as_millis() as u64, error = %err, "Retrying provider call");
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

fn compute_backoff(base: Duration, attempt: u32, err: &AppError) -> Duration {
    if let AppError::RateLimited {
        retry_after_secs: Some(secs),
    } = err
    {
        return Duration::from_secs((*secs).min(30));
    }
    let multiplier = 1u32.checked_shl(attempt.min(6)).unwrap_or(64);
    base.saturating_mul(multiplier).min(Duration::from_secs(15))
}
