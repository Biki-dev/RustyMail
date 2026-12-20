use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Notify};

/// Reference Gmail API per-user quota documented by Google (units per minute).
pub const GMAIL_REFERENCE_QUOTA_PER_MINUTE: u32 = 6_000;
/// Conservative default application-side budget (units per minute per account).
pub const DEFAULT_APP_QUOTA_BUDGET_PER_MINUTE: u32 = 4_000;
/// Units per minute reserved exclusively for interactive actions (opening emails, manual refresh).
pub const DEFAULT_INTERACTIVE_RESERVE_PER_MINUTE: u32 = 800;

/// Configurable internal cost estimates for Gmail API methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaCostConfig {
    pub list_messages: u32,
    pub get_metadata: u32,
    pub get_full: u32,
    pub get_profile: u32,
    pub history_list: u32,
}

impl Default for QuotaCostConfig {
    fn default() -> Self {
        Self {
            list_messages: 5,
            get_metadata: 20,
            get_full: 60,
            get_profile: 1,
            history_list: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaBudgetConfig {
    /// Reference upstream quota limit (units per minute per user).
    pub reference_limit_per_minute: u32,
    /// Conservative application budget (units per minute per account).
    pub budget_per_minute: u32,
    /// Capacity reserved for `RequestPriority::Interactive` requests.
    pub interactive_reserve_per_minute: u32,
    /// Rolling window duration (60 seconds in production).
    pub window: Duration,
    /// Per-method quota unit cost estimates.
    pub costs: QuotaCostConfig,
}

impl Default for QuotaBudgetConfig {
    fn default() -> Self {
        Self {
            reference_limit_per_minute: GMAIL_REFERENCE_QUOTA_PER_MINUTE,
            budget_per_minute: DEFAULT_APP_QUOTA_BUDGET_PER_MINUTE,
            interactive_reserve_per_minute: DEFAULT_INTERACTIVE_RESERVE_PER_MINUTE,
            window: Duration::from_secs(60),
            costs: QuotaCostConfig::default(),
        }
    }
}

impl QuotaBudgetConfig {
    pub fn effective_limit(&self, priority: RequestPriority) -> u32 {
        match priority {
            RequestPriority::Interactive => self.budget_per_minute,
            RequestPriority::Background => self
                .budget_per_minute
                .saturating_sub(self.interactive_reserve_per_minute),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestPriority {
    /// User-initiated actions (opening an email, manual inbox refresh).
    Interactive,
    /// Background sync / archive enumeration / body hydration.
    Background,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct QuotaMetricsSnapshot {
    pub requests_per_min: u64,
    pub units_per_min: u32,
    pub waiting_requests: u64,
    pub cache_hits: u64,
    pub duplicates_avoided: u64,
    pub retries: u64,
    pub rate_limit_errors: u64,
}

struct AccountBucket {
    entries: VecDeque<(Instant, u32)>,
    used_units: u32,
    waiting_interactive: u64,
    waiting_background: u64,
    cache_hits: u64,
    duplicates_avoided: u64,
    retries: u64,
    rate_limit_errors: u64,
    cooldown_until: Option<Instant>,
    in_flight: HashSet<String>,
}

impl AccountBucket {
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            used_units: 0,
            waiting_interactive: 0,
            waiting_background: 0,
            cache_hits: 0,
            duplicates_avoided: 0,
            retries: 0,
            rate_limit_errors: 0,
            cooldown_until: None,
            in_flight: HashSet::new(),
        }
    }

    fn prune(&mut self, now: Instant, window: Duration) {
        while let Some((ts, cost)) = self.entries.front().copied() {
            if now.saturating_duration_since(ts) >= window {
                self.entries.pop_front();
                self.used_units = self.used_units.saturating_sub(cost);
            } else {
                break;
            }
        }
        if let Some(until) = self.cooldown_until {
            if now >= until {
                self.cooldown_until = None;
            }
        }
    }

    fn can_spend(&self, cost: u32, limit: u32, priority: RequestPriority, now: Instant) -> bool {
        if let Some(until) = self.cooldown_until {
            if priority == RequestPriority::Background && now < until {
                return false;
            }
        }
        if priority == RequestPriority::Background && self.waiting_interactive > 0 {
            return false;
        }
        // Allow a single cost larger than limit when the window is completely empty
        // so oversized single calls never deadlock forever.
        if self.used_units == 0 && cost > limit {
            return true;
        }
        self.used_units.saturating_add(cost) <= limit
    }

    fn next_wait(&self, cost: u32, limit: u32, priority: RequestPriority, now: Instant, window: Duration) -> Duration {
        let mut wait = Duration::from_millis(50);

        if priority == RequestPriority::Background {
            if let Some(until) = self.cooldown_until {
                if now < until {
                    return until.saturating_duration_since(now).max(Duration::from_millis(10));
                }
            }
        }

        // Compute earliest point when enough rolling-window entries expire.
        let mut projected = self.used_units;
        for (ts, entry_cost) in &self.entries {
            if projected.saturating_add(cost) <= limit {
                break;
            }
            projected = projected.saturating_sub(*entry_cost);
            let expires_at = *ts + window;
            wait = expires_at
                .saturating_duration_since(now)
                .max(Duration::from_millis(5));
        }

        wait
    }

    fn snapshot(&mut self, now: Instant, window: Duration) -> QuotaMetricsSnapshot {
        self.prune(now, window);
        QuotaMetricsSnapshot {
            requests_per_min: self.entries.len() as u64,
            units_per_min: self.used_units,
            waiting_requests: self.waiting_interactive + self.waiting_background,
            cache_hits: self.cache_hits,
            duplicates_avoided: self.duplicates_avoided,
            retries: self.retries,
            rate_limit_errors: self.rate_limit_errors,
        }
    }
}

/// Shared, per-account rolling-window quota scheduler with priority reservation,
/// global cooldown on quota errors, and in-flight request deduplication.
pub struct AccountQuotaScheduler {
    config: QuotaBudgetConfig,
    buckets: Mutex<HashMap<String, AccountBucket>>,
    notify: Notify,
}

impl AccountQuotaScheduler {
    pub fn new(config: QuotaBudgetConfig) -> Self {
        Self {
            config,
            buckets: Mutex::new(HashMap::new()),
            notify: Notify::new(),
        }
    }

    pub fn config(&self) -> &QuotaBudgetConfig {
        &self.config
    }

    pub fn costs(&self) -> &QuotaCostConfig {
        &self.config.costs
    }

    fn key(account_email: &str) -> String {
        account_email.trim().to_lowercase()
    }

    /// Acquires `cost` quota units in the account's rolling window.
    /// Waits asynchronously until budget allows without busy-looping.
    /// Returns `(waited_duration, snapshot_after_acquire)`.
    pub async fn acquire(
        &self,
        account_email: &str,
        cost: u32,
        priority: RequestPriority,
    ) -> (Duration, QuotaMetricsSnapshot) {
        let key = Self::key(account_email);
        let limit = self.config.effective_limit(priority);
        let window = self.config.window;
        let started = Instant::now();
        let mut counted_wait = false;

        loop {
            let sleep_for = {
                let mut map = self.buckets.lock().await;
                let bucket = map.entry(key.clone()).or_insert_with(AccountBucket::new);
                let now = Instant::now();
                bucket.prune(now, window);

                if bucket.can_spend(cost, limit, priority, now) {
                    if counted_wait {
                        match priority {
                            RequestPriority::Interactive => {
                                bucket.waiting_interactive =
                                    bucket.waiting_interactive.saturating_sub(1);
                            }
                            RequestPriority::Background => {
                                bucket.waiting_background =
                                    bucket.waiting_background.saturating_sub(1);
                            }
                        }
                    }
                    bucket.entries.push_back((now, cost));
                    bucket.used_units = bucket.used_units.saturating_add(cost);
                    let snap = bucket.snapshot(now, window);
                    drop(map);
                    // Wake any background waiter if interactive finished? handled on drop/release.
                    return (started.elapsed(), snap);
                }

                if !counted_wait {
                    counted_wait = true;
                    match priority {
                        RequestPriority::Interactive => bucket.waiting_interactive += 1,
                        RequestPriority::Background => bucket.waiting_background += 1,
                    }
                }
                bucket.next_wait(cost, limit, priority, now, window)
            };

            let notified = self.notify.notified();
            tokio::select! {
                _ = tokio::time::sleep(sleep_for) => {}
                _ = notified => {}
            }
        }
    }

    /// Tries to reserve an in-flight request key for deduplication.
    /// Returns `Some(InFlightGuard)` if this caller owns the request,
    /// or `None` if an identical request is already in progress.
    pub async fn try_start_in_flight(
        self: &Arc<Self>,
        account_email: &str,
        request_key: &str,
    ) -> Option<InFlightGuard> {
        let key = Self::key(account_email);
        let mut map = self.buckets.lock().await;
        let bucket = map.entry(key.clone()).or_insert_with(AccountBucket::new);
        if bucket.in_flight.contains(request_key) {
            bucket.duplicates_avoided += 1;
            return None;
        }
        bucket.in_flight.insert(request_key.to_string());
        Some(InFlightGuard {
            scheduler: self.clone(),
            account_key: key,
            request_key: request_key.to_string(),
        })
    }

    /// Waits until an identical in-flight request finishes.
    pub async fn wait_in_flight(&self, account_email: &str, request_key: &str) {
        let key = Self::key(account_email);
        loop {
            let still_running = {
                let map = self.buckets.lock().await;
                map.get(&key)
                    .is_some_and(|b| b.in_flight.contains(request_key))
            };
            if !still_running {
                return;
            }
            let notified = self.notify.notified();
            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
    }

    pub async fn record_cache_hit(&self, account_email: &str) {
        let key = Self::key(account_email);
        let mut map = self.buckets.lock().await;
        let bucket = map.entry(key).or_insert_with(AccountBucket::new);
        bucket.cache_hits += 1;
    }

    pub async fn record_duplicate_avoided(&self, account_email: &str) {
        let key = Self::key(account_email);
        let mut map = self.buckets.lock().await;
        let bucket = map.entry(key).or_insert_with(AccountBucket::new);
        bucket.duplicates_avoided += 1;
    }

    pub async fn record_retry(&self, account_email: &str) {
        let key = Self::key(account_email);
        let mut map = self.buckets.lock().await;
        let bucket = map.entry(key).or_insert_with(AccountBucket::new);
        bucket.retries += 1;
    }

    /// Records a rate-limit/quota error and sets a background cooldown window.
    pub async fn record_rate_limit(&self, account_email: &str, cooldown: Duration) {
        let key = Self::key(account_email);
        let mut map = self.buckets.lock().await;
        let bucket = map.entry(key).or_insert_with(AccountBucket::new);
        bucket.rate_limit_errors += 1;
        let until = Instant::now() + cooldown;
        bucket.cooldown_until = Some(match bucket.cooldown_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    pub async fn snapshot(&self, account_email: &str) -> QuotaMetricsSnapshot {
        let key = Self::key(account_email);
        let mut map = self.buckets.lock().await;
        let bucket = map.entry(key).or_insert_with(AccountBucket::new);
        bucket.snapshot(Instant::now(), self.config.window)
    }
}

pub struct InFlightGuard {
    scheduler: Arc<AccountQuotaScheduler>,
    account_key: String,
    request_key: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let scheduler = self.scheduler.clone();
        let account_key = self.account_key.clone();
        let request_key = self.request_key.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut map = scheduler.buckets.lock().await;
                if let Some(bucket) = map.get_mut(&account_key) {
                    bucket.in_flight.remove(&request_key);
                }
                drop(map);
                scheduler.notify.notify_waiters();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_calculations_reserve_interactive_capacity() {
        let cfg = QuotaBudgetConfig::default();
        assert_eq!(cfg.reference_limit_per_minute, 6_000);
        assert_eq!(cfg.budget_per_minute, 4_000);
        assert_eq!(cfg.interactive_reserve_per_minute, 800);
        assert_eq!(cfg.effective_limit(RequestPriority::Interactive), 4_000);
        assert_eq!(cfg.effective_limit(RequestPriority::Background), 3_200);
    }

    #[tokio::test]
    async fn rolling_quota_accounting_and_per_account_isolation() {
        let scheduler = AccountQuotaScheduler::new(QuotaBudgetConfig {
            reference_limit_per_minute: 100,
            budget_per_minute: 100,
            interactive_reserve_per_minute: 20,
            window: Duration::from_millis(80),
            costs: QuotaCostConfig::default(),
        });

        // Account A consumes its full background budget (80 units).
        let (w1, snap_a) = scheduler
            .acquire("a@example.com", 80, RequestPriority::Background)
            .await;
        assert!(w1 < Duration::from_millis(20));
        assert_eq!(snap_a.units_per_min, 80);

        // Account B is completely isolated and does not wait.
        let (w_b, snap_b) = scheduler
            .acquire("b@example.com", 80, RequestPriority::Background)
            .await;
        assert!(w_b < Duration::from_millis(20));
        assert_eq!(snap_b.units_per_min, 80);

        // Account A's next background request must wait for the rolling window to expire.
        let (w2, _) = scheduler
            .acquire("a@example.com", 20, RequestPriority::Background)
            .await;
        assert!(w2 >= Duration::from_millis(60));
    }

    #[tokio::test]
    async fn interactive_priority_uses_reserved_capacity_over_background() {
        let scheduler = Arc::new(AccountQuotaScheduler::new(QuotaBudgetConfig {
            reference_limit_per_minute: 100,
            budget_per_minute: 100,
            interactive_reserve_per_minute: 30,
            window: Duration::from_millis(120),
            costs: QuotaCostConfig::default(),
        }));

        // Background fills up to its 70-unit limit.
        scheduler
            .acquire("u@example.com", 70, RequestPriority::Background)
            .await;

        // Interactive can still immediately spend from the 30-unit reserve!
        let (w_int, snap) = scheduler
            .acquire("u@example.com", 25, RequestPriority::Interactive)
            .await;
        assert!(w_int < Duration::from_millis(20));
        assert_eq!(snap.units_per_min, 95);
    }

    #[tokio::test]
    async fn multiple_workers_share_same_quota_budget() {
        let scheduler = Arc::new(AccountQuotaScheduler::new(QuotaBudgetConfig {
            reference_limit_per_minute: 100,
            budget_per_minute: 100,
            interactive_reserve_per_minute: 20,
            window: Duration::from_millis(80),
            costs: QuotaCostConfig::default(),
        }));

        let s1 = scheduler.clone();
        let s2 = scheduler.clone();
        let h1 = tokio::spawn(async move {
            s1.acquire("shared@example.com", 40, RequestPriority::Background)
                .await
        });
        let h2 = tokio::spawn(async move {
            s2.acquire("shared@example.com", 40, RequestPriority::Background)
                .await
        });
        let _ = tokio::join!(h1, h2);

        let snap = scheduler.snapshot("shared@example.com").await;
        assert_eq!(snap.units_per_min, 80);
        assert_eq!(snap.requests_per_min, 2);
    }

    #[tokio::test]
    async fn in_flight_deduplication_avoids_duplicate_requests() {
        let scheduler = Arc::new(AccountQuotaScheduler::new(QuotaBudgetConfig::default()));
        let guard = scheduler
            .try_start_in_flight("u@example.com", "full:m1")
            .await;
        assert!(guard.is_some());

        let dup = scheduler
            .try_start_in_flight("u@example.com", "full:m1")
            .await;
        assert!(dup.is_none());

        let snap = scheduler.snapshot("u@example.com").await;
        assert_eq!(snap.duplicates_avoided, 1);

        drop(guard);
        tokio::task::yield_now().await;
    }
}
