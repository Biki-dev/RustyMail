use crate::error::AppResult;
use crate::quota::{QuotaMetricsSnapshot, RequestPriority};
use async_trait::async_trait;
use mail_domain::{
    Account, AccountId, FetchedMessage, MailboxFolder, Message, MessageBody, MessageId,
    MessageLabel, MessagePage, MessageSummary, PageCursor, SyncScope, SyncState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageIdPage {
    pub provider_message_ids: Vec<String>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedIdentity {
    pub email: String,
}

#[async_trait]
pub trait AccountRepository: Send + Sync {
    async fn upsert(&self, account: &Account) -> AppResult<Account>;
    async fn get_by_id(&self, id: &AccountId) -> AppResult<Option<Account>>;
    async fn get_by_email(&self, email: &str) -> AppResult<Option<Account>>;
    async fn list(&self) -> AppResult<Vec<Account>>;
    async fn delete(&self, id: &AccountId) -> AppResult<()>;
}

#[async_trait]
pub trait MessageRepository: Send + Sync {
    async fn upsert_fetched(
        &self,
        account_id: &AccountId,
        msg: &FetchedMessage,
        now_ms: i64,
    ) -> AppResult<MessageSummary>;

    async fn upsert_fetched_batch(
        &self,
        account_id: &AccountId,
        msgs: &[FetchedMessage],
        now_ms: i64,
    ) -> AppResult<usize>;

    async fn save_body(
        &self,
        message_id: &MessageId,
        text_body: Option<&str>,
        sanitized_html_body: Option<&str>,
        now_ms: i64,
    ) -> AppResult<MessageBody>;

    async fn mark_body_failed(&self, message_id: &MessageId) -> AppResult<()>;

    async fn mark_as_read(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        now_ms: i64,
    ) -> AppResult<()>;

    async fn set_message_read(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        is_read: bool,
        now_ms: i64,
    ) -> AppResult<()>;

    async fn set_message_starred(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        is_starred: bool,
        now_ms: i64,
    ) -> AppResult<()>;

    async fn move_message_folder(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        target: MailboxFolder,
        now_ms: i64,
    ) -> AppResult<()>;

    async fn list_labels(&self, account_id: &AccountId) -> AppResult<Vec<MessageLabel>>;

    async fn create_label(
        &self,
        account_id: &AccountId,
        name: &str,
        color: &str,
        now_ms: i64,
    ) -> AppResult<MessageLabel>;

    async fn delete_label(
        &self,
        account_id: &AccountId,
        name: &str,
        now_ms: i64,
    ) -> AppResult<()>;

    async fn set_message_labels(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        labels: &[String],
        now_ms: i64,
    ) -> AppResult<Vec<String>>;

    async fn get_message(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
    ) -> AppResult<Option<Message>>;

    async fn get_message_summary(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
    ) -> AppResult<Option<MessageSummary>>;

    async fn list_folder(
        &self,
        account_id: &AccountId,
        folder: MailboxFolder,
        limit: usize,
        cursor: Option<&PageCursor>,
    ) -> AppResult<MessagePage>;

    async fn search(
        &self,
        account_id: &AccountId,
        query: &str,
        limit: usize,
    ) -> AppResult<(Vec<MessageSummary>, bool)>;

    async fn existing_provider_ids(
        &self,
        account_id: &AccountId,
        provider_ids: &[String],
    ) -> AppResult<Vec<String>>;

    async fn messages_needing_body(
        &self,
        account_id: &AccountId,
        limit: usize,
    ) -> AppResult<Vec<MessageSummary>>;

    async fn count_messages(&self, account_id: &AccountId) -> AppResult<u64>;
    async fn count_bodies(&self, account_id: &AccountId) -> AppResult<u64>;
}

#[async_trait]
pub trait SyncStateRepository: Send + Sync {
    async fn get(&self, account_id: &AccountId, scope: SyncScope) -> AppResult<Option<SyncState>>;
    async fn save(&self, state: &SyncState) -> AppResult<()>;
}

#[async_trait]
pub trait MailProvider: Send + Sync {
    fn is_configured(&self) -> bool;

    /// Runs the interactive desktop OAuth flow, persists refresh token securely,
    /// and returns the authenticated email identity.
    async fn connect_account(&self) -> AppResult<ConnectedIdentity>;

    /// Removes stored credentials for the given account email.
    async fn disconnect_account(&self, email: &str) -> AppResult<()>;

    /// Checks whether credentials exist for the given account email.
    async fn has_credentials(&self, email: &str) -> AppResult<bool>;

    /// Fetches the authenticated user's profile email from the provider.
    async fn get_profile_email(&self, email: &str) -> AppResult<String>;

    /// Lists message IDs for a page.
    async fn list_message_ids(
        &self,
        email: &str,
        label_ids: &[&str],
        query: Option<&str>,
        include_spam_trash: bool,
        page_token: Option<&str>,
        max_results: u32,
        priority: RequestPriority,
    ) -> AppResult<MessageIdPage>;

    /// Fetches metadata for a single message (headers, snippet, labels, internalDate).
    async fn get_message_metadata(
        &self,
        email: &str,
        provider_message_id: &str,
        priority: RequestPriority,
    ) -> AppResult<FetchedMessage>;

    /// Fetches the full message including parsed text and sanitized HTML bodies.
    async fn get_message_full(
        &self,
        email: &str,
        provider_message_id: &str,
        priority: RequestPriority,
    ) -> AppResult<FetchedMessage>;

    /// Returns the current per-account quota/request metrics snapshot if supported.
    async fn quota_metrics(&self, _email: &str) -> QuotaMetricsSnapshot {
        QuotaMetricsSnapshot::default()
    }

    /// Records a local cache hit for observability.
    async fn record_cache_hit(&self, _email: &str) {}
}
