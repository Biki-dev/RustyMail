use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("storage error: {0}")]
    Storage(String),

    #[error("provider not configured: {0}")]
    NotConfigured(String),

    #[error("authentication required: {0}")]
    AuthRequired(String),

    #[error("authentication failed: {0}")]
    AuthFailed(String),

    #[error("authentication cancelled")]
    AuthCancelled,

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("rate limited by provider (reason: {reason:?}, retry after {retry_after_secs:?}s)")]
    RateLimited {
        retry_after_secs: Option<u64>,
        reason: Option<String>,
    },

    #[error("temporary provider error: {0}")]
    TransientProvider(String),

    #[error("invalid pagination token")]
    InvalidPageToken,

    #[error("network offline or unreachable: {0}")]
    Offline(String),

    #[error("provider error: {0}")]
    Provider(String),

    #[error("account not found: {0}")]
    AccountNotFound(String),

    #[error("message not found: {0}")]
    MessageNotFound(String),

    #[error("domain error: {0}")]
    Domain(#[from] mail_domain::DomainError),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn is_rate_limited(&self) -> bool {
        matches!(self, AppError::RateLimited { .. })
    }

    pub fn is_offline_or_transient(&self) -> bool {
        matches!(
            self,
            AppError::Offline(_) | AppError::TransientProvider(_) | AppError::RateLimited { .. }
        )
    }

    pub fn is_auth_error(&self) -> bool {
        matches!(
            self,
            AppError::AuthRequired(_) | AppError::AuthFailed(_) | AppError::PermissionDenied(_)
        )
    }
}
