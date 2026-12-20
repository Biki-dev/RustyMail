use mail_application::AppError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GoogleError {
    #[error("missing Google OAuth client ID configuration")]
    MissingClientId,
    #[error("OAuth authorization cancelled by user")]
    AuthCancelled,
    #[error("OAuth state mismatch")]
    StateMismatch,
    #[error("invalid OAuth callback: {0}")]
    InvalidCallback(String),
    #[error("OAuth authorization timed out")]
    Timeout,
    #[error("token store error: {0}")]
    TokenStore(String),
    #[error("refresh token missing or revoked")]
    RefreshTokenUnavailable,
    #[error("failed to open system browser: {0}")]
    BrowserOpen(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("rate limited (reason: {reason:?})")]
    RateLimited {
        retry_after_secs: Option<u64>,
        reason: Option<String>,
    },
    #[error("permission denied (reason: {reason:?}): {message}")]
    PermissionDenied {
        reason: Option<String>,
        message: String,
    },
    #[error("temporary server error (HTTP {status})")]
    ServerError { status: u16 },
    #[error("unauthorized (HTTP 401)")]
    Unauthorized,
    #[error("invalid pagination token")]
    InvalidPageToken,
    #[error("invalid API response: {0}")]
    InvalidResponse(String),
    #[error("provider error (HTTP {status}): {message}")]
    Api { status: u16, message: String },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<GoogleError> for AppError {
    fn from(err: GoogleError) -> Self {
        match err {
            GoogleError::MissingClientId => AppError::NotConfigured(
                "Missing RUSTYMAIL_GOOGLE_CLIENT_ID. Set it in .env or your environment.".into(),
            ),
            GoogleError::AuthCancelled => AppError::AuthCancelled,
            GoogleError::StateMismatch | GoogleError::InvalidCallback(_) => {
                AppError::AuthFailed(err.to_string())
            }
            GoogleError::Timeout => AppError::AuthFailed(err.to_string()),
            GoogleError::RefreshTokenUnavailable | GoogleError::Unauthorized => {
                AppError::AuthRequired(err.to_string())
            }
            GoogleError::RateLimited {
                retry_after_secs,
                reason,
            } => AppError::RateLimited {
                retry_after_secs,
                reason,
            },
            GoogleError::PermissionDenied { message, reason } => AppError::PermissionDenied(
                match reason {
                    Some(r) => format!("{r}: {message}"),
                    None => message,
                },
            ),
            GoogleError::ServerError { .. } => AppError::TransientProvider(err.to_string()),
            GoogleError::InvalidPageToken => AppError::InvalidPageToken,
            GoogleError::Network(msg) => AppError::Offline(msg),
            other => AppError::Provider(other.to_string()),
        }
    }
}
