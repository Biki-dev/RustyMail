use crate::error::{AppError, AppResult};
use crate::quota::RequestPriority;
use crate::service::{now_ms, MailService};
use mail_domain::{Account, AccountId, SyncOverview, SyncScope, SyncState, SyncStatusKind};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex, Semaphore};
use tracing::{debug, info, warn};

pub const DEFAULT_CONCURRENCY: usize = 3;
pub const INITIAL_INBOX_BATCH: u32 = 50;
pub const ARCHIVE_PAGE_SIZE: u32 = 50;
pub const DEFAULT_BODY_HYDRATION_BATCH: usize = 2;
pub const DEFAULT_MAX_ARCHIVE_PAGES_PER_CYCLE: usize = 1;
pub const DEFAULT_RATE_LIMIT_BASE_SECS: u64 = 1;
pub const DEFAULT_RATE_LIMIT_CAP_SECS: u64 = 60;
pub const DEFAULT_INBOX_POLL_INTERVAL_SECS: u64 = 60;

#[derive(Debug, Clone)]
pub struct SyncConfig {
    pub concurrency: usize,
    pub inbox_batch_size: u32,
    pub archive_page_size: u32,
    /// Number of bodies to hydrate conservatively during background archive sync.
    pub body_hydration_batch: usize,
    /// Whether to hydrate bodies immediately after the initial inbox metadata load.
    /// Defaults to `false` so startup only consumes metadata quota units.
    pub hydrate_after_inbox: bool,
    pub max_retries: u32,
    pub base_backoff: Duration,
    /// Starting backoff on HTTP 403/429 quota errors (must be >= 1s in production).
    pub rate_limit_base_backoff: Duration,
    pub rate_limit_max_backoff: Duration,
    /// Upper bound on archive pages fetched per sync cycle (None = run until exhausted).
    pub max_archive_pages_per_cycle: Option<usize>,
    /// Delay between consecutive archive pages to keep burst pressure low.
    pub archive_page_interval: Duration,
    /// Interval between automatic background checks for newly received mail.
    pub inbox_poll_interval: Duration,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            inbox_batch_size: INITIAL_INBOX_BATCH,
            archive_page_size: ARCHIVE_PAGE_SIZE,
            body_hydration_batch: DEFAULT_BODY_HYDRATION_BATCH,
            hydrate_after_inbox: false,
            max_retries: 4,
            base_backoff: Duration::from_secs(DEFAULT_RATE_LIMIT_BASE_SECS),
            rate_limit_base_backoff: Duration::from_secs(DEFAULT_RATE_LIMIT_BASE_SECS),
            rate_limit_max_backoff: Duration::from_secs(DEFAULT_RATE_LIMIT_CAP_SECS),
            max_archive_pages_per_cycle: Some(DEFAULT_MAX_ARCHIVE_PAGES_PER_CYCLE),
            archive_page_interval: Duration::from_millis(500),
            inbox_poll_interval: Duration::from_secs(DEFAULT_INBOX_POLL_INTERVAL_SECS),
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
    retry_after_ms: Arc<AtomicI64>,
    status_message: Arc<Mutex<Option<String>>>,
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
            retry_after_ms: Arc::new(AtomicI64::new(0)),
            status_message: Arc::new(Mutex::new(None)),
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
        self.retry_after_ms.store(0, Ordering::Relaxed);
        let _ = self.tx.send(SyncEvent::Resumed {
            account_id: account_id.clone(),
        });
    }

    pub async fn overview(&self, account_id: &AccountId) -> AppResult<SyncOverview> {
        let mut ov = self
            .service
            .get_sync_overview(
                account_id,
                self.is_paused(),
                self.is_offline(),
                self.is_running(),
            )
            .await?;
        let retry_ms = self.retry_after_ms.load(Ordering::Relaxed);
        ov.retry_after_ms = (retry_ms > 0).then_some(retry_ms);
        ov.status_message = self.status_message.lock().await.clone();
        Ok(ov)
    }

    async fn set_status_message(&self, msg: Option<String>, retry_after_ms: i64) {
        self.retry_after_ms.store(retry_after_ms, Ordering::Relaxed);
        *self.status_message.lock().await = msg;
    }

    async fn emit_progress(&self, account_id: &AccountId) {
        if let Ok(overview) = self.overview(account_id).await {
            let _ = self.tx.send(SyncEvent::Progress {
                overview: Box::new(overview),
            });
        }
    }

    /// Runs a quota-aware sync cycle:
    /// 1. Fetch newest inbox metadata ONLY (skipping already-cached message IDs).
    /// 2. Optionally hydrate a small conservative batch of bodies (disabled by default on startup).
    /// 3. Continue resumable archive metadata enumeration in bounded batches with quota backoff.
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
            Ok(()) => {
                self.set_status_message(None, 0).await;
                self.emit_progress(account_id).await;
                self.overview(account_id).await
            }
            Err(err) if err.is_rate_limited() => {
                // Keep checkpoint intact and surface clear rate-limit status without crashing.
                self.set_status_message(
                    Some(
                        "Archive synchronization paused due to rate limiting. Retrying shortly."
                            .to_string(),
                    ),
                    now_ms() + self.config.rate_limit_base_backoff.as_millis() as i64,
                )
                .await;
                self.emit_progress(account_id).await;
                let _ = self.tx.send(SyncEvent::Error {
                    account_id: account_id.clone(),
                    message: "Archive synchronization paused due to rate limiting. Retrying shortly."
                        .to_string(),
                });
                Err(err)
            }
            Err(err) => {
                if matches!(err, AppError::Offline(_)) {
                    self.offline.store(true, Ordering::Relaxed);
                }
                self.set_status_message(Some(err.to_string()), 0).await;
                self.emit_progress(account_id).await;
                let _ = self.tx.send(SyncEvent::Error {
                    account_id: account_id.clone(),
                    message: err.to_string(),
                });
                Err(err)
            }
        }
    }

    /// Runs only the fast initial inbox metadata fetch (newest 50 INBOX messages, skipping cached).
    pub async fn sync_inbox_only(&self, account_id: &AccountId) -> AppResult<usize> {
        let account = self.service.get_account(account_id).await?;
        self.sync_inbox_phase(&account).await
    }

    /// Checks once for newly received inbox messages without overlapping an active sync.
    pub async fn poll_new_mail_once(&self, account_id: &AccountId) -> AppResult<usize> {
        if self.paused.load(Ordering::Relaxed) {
            return Ok(0);
        }
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok(0);
        }

        let res = async {
            let account = self.service.get_account(account_id).await?;
            self.sync_inbox_phase_with_priority(&account, RequestPriority::Background)
                .await
        }
        .await;

        self.running.store(false, Ordering::SeqCst);
        self.emit_progress(account_id).await;
        res
    }

    /// Spawns a background loop that periodically polls for newly received mail across accounts.
    pub fn start_auto_poll(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let engine = self.clone();
        let interval = engine.config.inbox_poll_interval.max(Duration::from_secs(10));
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Skip immediate first tick since startup already runs initial sync.
            ticker.tick().await;
            loop {
                ticker.tick().await;
                if engine.paused.load(Ordering::Relaxed) || !engine.service.is_provider_configured()
                {
                    continue;
                }
                if let Ok(accounts) = engine.service.list_accounts().await {
                    for account in accounts {
                        if let Err(err) = engine.poll_new_mail_once(&account.id).await {
                            debug!(account_id = %account.id, error = %err, "Auto-poll for new mail failed");
                        }
                    }
                }
            }
        })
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
        self.set_status_message(None, 0).await;

        // Phase 1: Metadata-first inbox sync (never fetches full bodies).
        if !self.paused.load(Ordering::Relaxed) {
            self.sync_inbox_phase(&account).await?;
        }

        // Phase 2: Optional conservative body hydration (false by default for startup).
        if self.config.hydrate_after_inbox && !self.paused.load(Ordering::Relaxed) {
            self.hydrate_recent_bodies(&account).await?;
        }

        // Phase 3: Controlled resumable archive enumeration (excluding Spam & Trash).
        let mut pages_done = 0usize;
        while !self.paused.load(Ordering::Relaxed) {
            if let Some(max_pages) = self.config.max_archive_pages_per_cycle {
                if pages_done >= max_pages {
                    break;
                }
            }

            if pages_done > 0 && !self.config.archive_page_interval.is_zero() {
                tokio::time::sleep(self.config.archive_page_interval).await;
            }

            let next_token = self.sync_single_archive_page(&account).await?;
            pages_done += 1;

            // Hydrate at most a tiny conservative batch after archive metadata.
            if self.config.body_hydration_batch > 0 && !self.paused.load(Ordering::Relaxed) {
                match self.hydrate_recent_bodies(&account).await {
                    Ok(_) => {}
                    Err(err) if err.is_rate_limited() => {
                        self.mark_scope_rate_limited(&account.id, SyncScope::Archive, &err)
                            .await;
                        return Err(err);
                    }
                    Err(err) if err.is_auth_error() => return Err(err),
                    Err(err) => {
                        warn!(account_id = %account.id, error = %err, "Background body hydration stopped");
                    }
                }
            }

            if next_token.is_none() {
                break;
            }
        }

        Ok(())
    }

    async fn mark_scope_rate_limited(
        &self,
        account_id: &AccountId,
        scope: SyncScope,
        err: &AppError,
    ) {
        if let Ok(Some(mut state)) = self.service.sync_states.get(account_id, scope).await {
            state.status = SyncStatusKind::RateLimited;
            state.last_error = Some(err.to_string());
            state.updated_at_ms = now_ms();
            let _ = self.service.sync_states.save(&state).await;
        }
    }

    async fn sync_inbox_phase(&self, account: &Account) -> AppResult<usize> {
        self.sync_inbox_phase_with_priority(account, RequestPriority::Interactive)
            .await
    }

    async fn sync_inbox_phase_with_priority(
        &self,
        account: &Account,
        priority: RequestPriority,
    ) -> AppResult<usize> {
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
            .retry_with_backoff(&account.id, SyncScope::Inbox, || {
                let email = account.email.clone();
                let batch = self.config.inbox_batch_size;
                let provider = self.service.provider.clone();
                async move {
                    provider
                        .list_message_ids(
                            &email,
                            &["INBOX"],
                            None,
                            false,
                            None,
                            batch,
                            priority,
                        )
                        .await
                }
            })
            .await;

        let id_page = match list_res {
            Ok(p) => p,
            Err(err) => {
                state.status = if err.is_rate_limited() {
                    SyncStatusKind::RateLimited
                } else {
                    SyncStatusKind::Error
                };
                state.last_error = Some(err.to_string());
                state.updated_at_ms = now_ms();
                let _ = self.service.sync_states.save(&state).await;
                return Err(err);
            }
        };

        // Metadata-first AND skip messages already cached in SQLite!
        let saved = match self
            .retry_with_backoff(&account.id, SyncScope::Inbox, || {
                let ids = &id_page.provider_message_ids;
                async move {
                    self.fetch_and_persist_metadata(account, ids, true, priority)
                        .await
                }
            })
            .await
        {
            Ok(n) => n,
            Err(err) => {
                state.status = if err.is_rate_limited() {
                    SyncStatusKind::RateLimited
                } else {
                    SyncStatusKind::Error
                };
                state.last_error = Some(err.to_string());
                state.updated_at_ms = now_ms();
                let _ = self.service.sync_states.save(&state).await;
                return Err(err);
            }
        };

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
        info!(account_id = %account.id, new_messages = saved, "Inbox metadata sync completed");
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
            .retry_with_backoff(&account.id, SyncScope::Archive, || {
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
                            RequestPriority::Background,
                        )
                        .await
                }
            })
            .await;

        let id_page = match list_res {
            Ok(p) => p,
            Err(AppError::InvalidPageToken) => {
                warn!(account_id = %account.id, "Archive page token expired/invalid; restarting enumeration");
                state.page_token = None;
                state.status = SyncStatusKind::Idle;
                state.last_error = None;
                state.updated_at_ms = now_ms();
                self.service.sync_states.save(&state).await?;
                return Ok(Some(String::new()));
            }
            Err(err) => {
                // Preserve `state.page_token` intact so sync resumes cleanly!
                state.status = if err.is_rate_limited() {
                    SyncStatusKind::RateLimited
                } else {
                    SyncStatusKind::Error
                };
                state.last_error = Some(err.to_string());
                state.updated_at_ms = now_ms();
                let _ = self.service.sync_states.save(&state).await;
                return Err(err);
            }
        };

        let saved = match self
            .retry_with_backoff(&account.id, SyncScope::Archive, || {
                let ids = &id_page.provider_message_ids;
                async move {
                    self.fetch_and_persist_metadata(
                        account,
                        ids,
                        true,
                        RequestPriority::Background,
                    )
                    .await
                }
            })
            .await
        {
            Ok(n) => n,
            Err(err) => {
                // DO NOT advance `state.page_token` when metadata fetch hits quota/auth failure!
                state.status = if err.is_rate_limited() {
                    SyncStatusKind::RateLimited
                } else {
                    SyncStatusKind::Error
                };
                state.last_error = Some(err.to_string());
                state.updated_at_ms = now_ms();
                let _ = self.service.sync_states.save(&state).await;
                return Err(err);
            }
        };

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
        priority: RequestPriority,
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
            let mut skipped = 0usize;
            let filtered: Vec<String> = provider_ids
                .iter()
                .filter(|id| {
                    if existing.contains(*id) {
                        skipped += 1;
                        false
                    } else {
                        true
                    }
                })
                .cloned()
                .collect();
            for _ in 0..skipped {
                self.service.provider.record_cache_hit(&account.email).await;
            }
            if skipped > 0 {
                debug!(account_id = %account.id, skipped, "Skipped already-cached message metadata");
            }
            filtered
        } else {
            provider_ids.to_vec()
        };

        if ids_to_fetch.is_empty() {
            return Ok(0);
        }

        let semaphore = Arc::new(Semaphore::new(self.config.concurrency.max(1)));
        let abort_flag = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(ids_to_fetch.len());

        for pid in ids_to_fetch {
            let sem = semaphore.clone();
            let provider = self.service.provider.clone();
            let email = account.email.clone();
            let max_retries = self.config.max_retries;
            let base_backoff = self.config.base_backoff;
            let rl_base = self.config.rate_limit_base_backoff;
            let rl_max = self.config.rate_limit_max_backoff;
            let abort = abort_flag.clone();
            let paused = self.paused.clone();

            handles.push(tokio::spawn(async move {
                if abort.load(Ordering::Relaxed) || paused.load(Ordering::Relaxed) {
                    return None;
                }
                let Ok(_permit) = sem.acquire_owned().await else {
                    return None;
                };
                if abort.load(Ordering::Relaxed) || paused.load(Ordering::Relaxed) {
                    return None;
                }
                let mut attempt = 0u32;
                loop {
                    match provider.get_message_metadata(&email, &pid, priority).await {
                        Ok(msg) => return Some(Ok(msg)),
                        Err(err) if err.is_rate_limited() => {
                            // Stop remaining aggressive loop immediately on quota error!
                            abort.store(true, Ordering::Relaxed);
                            let _ = compute_rate_limit_backoff(rl_base, rl_max, attempt, &err);
                            return Some(Err(err));
                        }
                        Err(err) if err.is_offline_or_transient() && attempt < max_retries => {
                            let delay = compute_backoff(base_backoff, attempt, &err);
                            attempt += 1;
                            tokio::time::sleep(delay).await;
                        }
                        Err(err) => {
                            if err.is_auth_error() {
                                abort.store(true, Ordering::Relaxed);
                            }
                            warn!(provider_message_id = %pid, error = %err, "Skipping failed message metadata fetch");
                            return Some(Err(err));
                        }
                    }
                }
            }));
        }

        let mut fetched = Vec::new();
        let mut fatal_error: Option<AppError> = None;

        for handle in handles {
            if let Ok(Some(res)) = handle.await {
                match res {
                    Ok(msg) => fetched.push(msg),
                    Err(err) if err.is_auth_error() || err.is_rate_limited() => {
                        if fatal_error.is_none() {
                            fatal_error = Some(err);
                        }
                    }
                    Err(_) => {}
                }
            }
        }

        // Persist whatever succeeded before surfacing a quota/auth error so nothing is wasted.
        let saved = if !fetched.is_empty() {
            self.service
                .messages
                .upsert_fetched_batch(&account.id, &fetched, now_ms())
                .await?
        } else {
            0
        };

        if let Some(err) = fatal_error {
            return Err(err);
        }

        Ok(saved)
    }

    pub async fn hydrate_recent_bodies(&self, account: &Account) -> AppResult<usize> {
        if self.config.body_hydration_batch == 0 {
            return Ok(0);
        }

        let pending = self
            .service
            .messages
            .messages_needing_body(&account.id, self.config.body_hydration_batch)
            .await?;

        if pending.is_empty() {
            return Ok(0);
        }

        let semaphore = Arc::new(Semaphore::new(self.config.concurrency.max(1)));
        let abort_flag = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(pending.len());

        for summary in pending {
            let sem = semaphore.clone();
            let provider = self.service.provider.clone();
            let messages = self.service.messages.clone();
            let email = account.email.clone();
            let account_id = account.id.clone();
            let max_retries = self.config.max_retries;
            let base_backoff = self.config.base_backoff;
            let abort = abort_flag.clone();
            let paused = self.paused.clone();

            handles.push(tokio::spawn(async move {
                if abort.load(Ordering::Relaxed) || paused.load(Ordering::Relaxed) {
                    return None;
                }
                let Ok(_permit) = sem.acquire_owned().await else {
                    return None;
                };
                if abort.load(Ordering::Relaxed) || paused.load(Ordering::Relaxed) {
                    return None;
                }
                let mut attempt = 0u32;
                loop {
                    match provider
                        .get_message_full(
                            &email,
                            &summary.provider_message_id,
                            RequestPriority::Background,
                        )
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
                                return Some(Ok(summary.id.to_string()));
                            }
                            return None;
                        }
                        Err(err) if err.is_rate_limited() => {
                            // Never mark body permanently failed on quota errors; stop burst immediately.
                            abort.store(true, Ordering::Relaxed);
                            return Some(Err(err));
                        }
                        Err(err) if err.is_offline_or_transient() && attempt < max_retries => {
                            let delay = compute_backoff(base_backoff, attempt, &err);
                            attempt += 1;
                            tokio::time::sleep(delay).await;
                        }
                        Err(err) => {
                            warn!(message_id = %summary.id, error = %err, "Failed body hydration");
                            if !err.is_offline_or_transient() && !err.is_auth_error() {
                                let _ = messages.mark_body_failed(&summary.id).await;
                            }
                            if err.is_auth_error() {
                                abort.store(true, Ordering::Relaxed);
                            }
                            return Some(Err(err));
                        }
                    }
                }
            }));
        }

        let mut hydrated = 0usize;
        let mut fatal_error: Option<AppError> = None;

        for handle in handles {
            if let Ok(Some(res)) = handle.await {
                match res {
                    Ok(message_id) => {
                        hydrated += 1;
                        let _ = self.tx.send(SyncEvent::BodyHydrated {
                            account_id: account.id.clone(),
                            message_id,
                        });
                    }
                    Err(err) if err.is_rate_limited() || err.is_auth_error() => {
                        if fatal_error.is_none() {
                            fatal_error = Some(err);
                        }
                    }
                    Err(_) => {}
                }
            }
        }

        if let Some(err) = fatal_error {
            return Err(err);
        }

        Ok(hydrated)
    }

    async fn retry_with_backoff<F, Fut, T>(
        &self,
        account_id: &AccountId,
        scope: SyncScope,
        mut op: F,
    ) -> AppResult<T>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = AppResult<T>>,
    {
        let mut attempt = 0u32;
        loop {
            if self.paused.load(Ordering::Relaxed) {
                return Err(AppError::TransientProvider(
                    "Sync paused".to_string(),
                ));
            }
            match op().await {
                Ok(val) => return Ok(val),
                Err(err) if err.is_offline_or_transient() && attempt < self.config.max_retries => {
                    let delay = if err.is_rate_limited() {
                        compute_rate_limit_backoff(
                            self.config.rate_limit_base_backoff,
                            self.config.rate_limit_max_backoff,
                            attempt,
                            &err,
                        )
                    } else {
                        compute_backoff(self.config.base_backoff, attempt, &err)
                    };

                    if err.is_rate_limited() {
                        self.mark_scope_rate_limited(account_id, scope, &err).await;
                        self.set_status_message(
                            Some(
                                "Archive synchronization paused due to rate limiting. Retrying shortly."
                                    .to_string(),
                            ),
                            now_ms() + delay.as_millis() as i64,
                        )
                        .await;
                        self.emit_progress(account_id).await;
                    }

                    warn!(
                        attempt = attempt + 1,
                        delay_ms = delay.as_millis() as u64,
                        error = %err,
                        "Retrying provider call with backoff"
                    );
                    attempt += 1;
                    tokio::time::sleep(delay).await;
                }
                Err(err) => return Err(err),
            }
        }
    }
}

pub fn compute_rate_limit_backoff(
    base: Duration,
    max_cap: Duration,
    attempt: u32,
    err: &AppError,
) -> Duration {
    if let AppError::RateLimited {
        retry_after_secs: Some(secs),
        ..
    } = err
    {
        return Duration::from_secs(*secs).min(max_cap);
    }
    let multiplier = 1u32.checked_shl(attempt.min(6)).unwrap_or(64);
    let raw = base.saturating_mul(multiplier).min(max_cap);
    // Deterministic lightweight jitter (+0..20% based on current subsec nanos).
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let jitter_max = (raw.as_millis() as u64) / 5;
    let jitter_ms = if jitter_max > 0 {
        nanos % jitter_max
    } else {
        0
    };
    (raw + Duration::from_millis(jitter_ms)).min(max_cap)
}

fn compute_backoff(base: Duration, attempt: u32, err: &AppError) -> Duration {
    if let AppError::RateLimited {
        retry_after_secs: Some(secs),
        ..
    } = err
    {
        return Duration::from_secs((*secs).min(60));
    }
    let multiplier = 1u32.checked_shl(attempt.min(6)).unwrap_or(64);
    base.saturating_mul(multiplier).min(Duration::from_secs(30))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_backoff_grows_exponentially_and_respects_retry_after() {
        let base = Duration::from_secs(1);
        let cap = Duration::from_secs(60);
        let err_no_hint = AppError::RateLimited {
            retry_after_secs: None,
            reason: Some("rateLimitExceeded".into()),
        };

        let d0 = compute_rate_limit_backoff(base, cap, 0, &err_no_hint);
        let d1 = compute_rate_limit_backoff(base, cap, 1, &err_no_hint);
        let d2 = compute_rate_limit_backoff(base, cap, 2, &err_no_hint);
        let d10 = compute_rate_limit_backoff(base, cap, 10, &err_no_hint);

        assert!(d0 >= Duration::from_secs(1) && d0 <= Duration::from_millis(1200));
        assert!(d1 >= Duration::from_secs(2) && d1 <= Duration::from_millis(2400));
        assert!(d2 >= Duration::from_secs(4) && d2 <= Duration::from_millis(4800));
        assert!(d10 <= cap);

        let err_retry_after = AppError::RateLimited {
            retry_after_secs: Some(9),
            reason: Some("userRateLimitExceeded".into()),
        };
        assert_eq!(
            compute_rate_limit_backoff(base, cap, 0, &err_retry_after),
            Duration::from_secs(9)
        );
    }
}
