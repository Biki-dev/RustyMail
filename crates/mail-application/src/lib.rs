pub mod error;
pub mod ports;
pub mod quota;
pub mod service;
pub mod sync_worker;

pub use error::{AppError, AppResult};
pub use ports::{
    AccountRepository, ConnectedIdentity, MailProvider, MessageIdPage, MessageRepository,
    SyncStateRepository,
};
pub use quota::{
    AccountQuotaScheduler, InFlightGuard, QuotaBudgetConfig, QuotaCostConfig, QuotaMetricsSnapshot,
    RequestPriority, DEFAULT_APP_QUOTA_BUDGET_PER_MINUTE, DEFAULT_INTERACTIVE_RESERVE_PER_MINUTE,
    GMAIL_REFERENCE_QUOTA_PER_MINUTE,
};
pub use service::{now_ms, MailService};
pub use sync_worker::{SyncConfig, SyncEngine, SyncEvent};
