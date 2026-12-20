use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountId(pub String);

impl AccountId {
    pub fn new(id: impl Into<String>) -> Result<Self, DomainError> {
        let value = id.into().trim().to_string();
        if value.is_empty() {
            return Err(DomainError::EmptyIdentifier("account_id"));
        }
        Ok(Self(value))
    }

    pub fn generate() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Gmail,
}

impl Provider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Provider::Gmail => "gmail",
        }
    }

    pub fn from_db_str(s: &str) -> Result<Self, DomainError> {
        match s {
            "gmail" => Ok(Provider::Gmail),
            other => Err(DomainError::InvalidProvider(other.to_string())),
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub email: String,
    pub provider: Provider,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl Account {
    pub fn new(
        id: AccountId,
        email: impl Into<String>,
        provider: Provider,
        now_ms: i64,
    ) -> Result<Self, DomainError> {
        let email = email.into().trim().to_lowercase();
        if email.is_empty() || !email.contains('@') {
            return Err(DomainError::InvalidEmail(email));
        }
        Ok(Self {
            id,
            email,
            provider,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    #[error("identifier '{0}' cannot be empty")]
    EmptyIdentifier(&'static str),
    #[error("invalid email address: '{0}'")]
    InvalidEmail(String),
    #[error("unsupported provider: '{0}'")]
    InvalidProvider(String),
    #[error("invalid sync scope: '{0}'")]
    InvalidSyncScope(String),
    #[error("invalid sync status: '{0}'")]
    InvalidSyncStatus(String),
    #[error("invalid body state: '{0}'")]
    InvalidBodyState(String),
}
