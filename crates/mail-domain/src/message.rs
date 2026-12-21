use crate::account::{AccountId, DomainError};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(pub String);

impl MessageId {
    pub fn new(id: impl Into<String>) -> Result<Self, DomainError> {
        let value = id.into().trim().to_string();
        if value.is_empty() {
            return Err(DomainError::EmptyIdentifier("message_id"));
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

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailAddress {
    pub name: Option<String>,
    pub email: String,
}

impl EmailAddress {
    pub fn new(name: Option<String>, email: impl Into<String>) -> Self {
        let cleaned_name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        Self {
            name: cleaned_name,
            email: email.into().trim().to_string(),
        }
    }

    pub fn display_name(&self) -> &str {
        if let Some(name) = &self.name {
            name.as_str()
        } else if !self.email.is_empty() {
            self.email.as_str()
        } else {
            "Unknown sender"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecipientKind {
    To,
    Cc,
    Bcc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    pub kind: RecipientKind,
    pub address: EmailAddress,
}

impl Recipient {
    pub fn to(address: EmailAddress) -> Self {
        Self {
            kind: RecipientKind::To,
            address,
        }
    }

    pub fn cc(address: EmailAddress) -> Self {
        Self {
            kind: RecipientKind::Cc,
            address,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMetadata {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyState {
    Missing,
    Pending,
    Available,
    Failed,
}

impl BodyState {
    pub fn as_str(&self) -> &'static str {
        match self {
            BodyState::Missing => "missing",
            BodyState::Pending => "pending",
            BodyState::Available => "available",
            BodyState::Failed => "failed",
        }
    }

    pub fn from_db_str(s: &str) -> Result<Self, DomainError> {
        match s {
            "missing" => Ok(BodyState::Missing),
            "pending" => Ok(BodyState::Pending),
            "available" => Ok(BodyState::Available),
            "failed" => Ok(BodyState::Failed),
            other => Err(DomainError::InvalidBodyState(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageBody {
    pub message_id: MessageId,
    pub text_body: Option<String>,
    pub sanitized_html_body: Option<String>,
    pub downloaded_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MailboxFolder {
    #[default]
    Inbox,
    Starred,
    Sent,
    Drafts,
    Archive,
    Spam,
    Trash,
}

impl MailboxFolder {
    pub fn as_str(&self) -> &'static str {
        match self {
            MailboxFolder::Inbox => "inbox",
            MailboxFolder::Starred => "starred",
            MailboxFolder::Sent => "sent",
            MailboxFolder::Drafts => "drafts",
            MailboxFolder::Archive => "archive",
            MailboxFolder::Spam => "spam",
            MailboxFolder::Trash => "trash",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageLabel {
    pub id: String,
    pub account_id: AccountId,
    pub name: String,
    pub color: String,
}

/// Lightweight message representation for lists (no body content loaded).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSummary {
    pub id: MessageId,
    pub account_id: AccountId,
    pub provider_message_id: String,
    pub provider_thread_id: String,
    pub sender: EmailAddress,
    pub recipients: Vec<Recipient>,
    pub subject: String,
    pub snippet: String,
    pub internal_date_ms: i64,
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub custom_labels: Vec<String>,
    pub is_read: bool,
    pub is_starred: bool,
    pub has_attachments: bool,
    pub attachments: Vec<AttachmentMetadata>,
    pub body_state: BodyState,
}

impl MessageSummary {
    pub fn display_subject(&self) -> &str {
        if self.subject.trim().is_empty() {
            "(no subject)"
        } else {
            self.subject.as_str()
        }
    }

    pub fn has_label(&self, label: &str) -> bool {
        self.label_ids.iter().any(|l| l.eq_ignore_ascii_case(label))
    }
}

/// Full message with optional body payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub summary: MessageSummary,
    pub body: Option<MessageBody>,
}

/// Keyset cursor for stable descending pagination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageCursor {
    pub internal_date_ms: i64,
    pub id: MessageId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePage {
    pub items: Vec<MessageSummary>,
    pub next_cursor: Option<PageCursor>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub query: String,
    pub items: Vec<MessageSummary>,
    pub total_indexed_messages: u64,
    pub total_indexed_bodies: u64,
    pub archive_sync_complete: bool,
    pub has_more: bool,
}

/// Provider-neutral message payload returned when fetching a message from a remote provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedMessage {
    pub provider_message_id: String,
    pub provider_thread_id: String,
    pub sender: EmailAddress,
    pub recipients: Vec<Recipient>,
    pub subject: String,
    pub snippet: String,
    pub internal_date_ms: i64,
    pub label_ids: Vec<String>,
    pub is_read: bool,
    pub is_starred: bool,
    pub attachments: Vec<AttachmentMetadata>,
    pub text_body: Option<String>,
    pub sanitized_html_body: Option<String>,
    pub body_loaded: bool,
}
