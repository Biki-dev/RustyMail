pub mod error;
pub mod ports;
pub mod service;
pub mod sync_worker;

pub use error::{AppError, AppResult};
pub use ports::{
    AccountRepository, ConnectedIdentity, MailProvider, MessageIdPage, MessageRepository,
    SyncStateRepository,
};
pub use service::{now_ms, MailService};
pub use sync_worker::{SyncConfig, SyncEngine, SyncEvent};
