use mail_application::AppError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("domain error: {0}")]
    Domain(#[from] mail_domain::DomainError),
    #[error("database task panicked: {0}")]
    Join(String),
    #[error("sqlite lock poisoned")]
    LockPoisoned,
    #[error("FTS5 is not available in this SQLite build")]
    Fts5Unavailable,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<StorageError> for AppError {
    fn from(err: StorageError) -> Self {
        AppError::Storage(err.to_string())
    }
}
