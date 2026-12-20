use crate::account::{AccountId, DomainError};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncScope {
    Inbox,
    Archive,
}

impl SyncScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            SyncScope::Inbox => "inbox",
            SyncScope::Archive => "archive",
        }
    }

    pub fn from_db_str(s: &str) -> Result<Self, DomainError> {
        match s {
            "inbox" => Ok(SyncScope::Inbox),
            "archive" => Ok(SyncScope::Archive),
            other => Err(DomainError::InvalidSyncScope(other.to_string())),
        }
    }
}

impl fmt::Display for SyncScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatusKind {
    Idle,
    Syncing,
    Paused,
    RateLimited,
    Completed,
    Error,
}

impl SyncStatusKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SyncStatusKind::Idle => "idle",
            SyncStatusKind::Syncing => "syncing",
            SyncStatusKind::Paused => "paused",
            SyncStatusKind::RateLimited => "rate_limited",
            SyncStatusKind::Completed => "completed",
            SyncStatusKind::Error => "error",
        }
    }

    pub fn from_db_str(s: &str) -> Result<Self, DomainError> {
        match s {
            "idle" => Ok(SyncStatusKind::Idle),
            "syncing" => Ok(SyncStatusKind::Syncing),
            "paused" => Ok(SyncStatusKind::Paused),
            "rate_limited" => Ok(SyncStatusKind::RateLimited),
            "completed" => Ok(SyncStatusKind::Completed),
            "error" => Ok(SyncStatusKind::Error),
            other => Err(DomainError::InvalidSyncStatus(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    pub account_id: AccountId,
    pub scope: SyncScope,
    pub page_token: Option<String>,
    pub status: SyncStatusKind,
    pub last_successful_sync_ms: Option<i64>,
    pub last_error: Option<String>,
    pub updated_at_ms: i64,
}

impl SyncState {
    pub fn initial(account_id: AccountId, scope: SyncScope, now_ms: i64) -> Self {
        Self {
            account_id,
            scope,
            page_token: None,
            status: SyncStatusKind::Idle,
            last_successful_sync_ms: None,
            last_error: None,
            updated_at_ms: now_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncOverview {
    pub account_id: AccountId,
    pub inbox: SyncState,
    pub archive: SyncState,
    pub indexed_messages: u64,
    pub hydrated_bodies: u64,
    pub is_paused: bool,
    pub is_offline: bool,
    pub is_running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_message: Option<String>,
}
