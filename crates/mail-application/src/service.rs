use crate::error::{AppError, AppResult};
use crate::ports::{AccountRepository, MailProvider, MessageRepository, SyncStateRepository};
use crate::quota::RequestPriority;
use chrono::Utc;
use mail_domain::{
    Account, AccountId, BodyState, MailboxFolder, Message, MessageId, MessageLabel, MessagePage,
    PageCursor, Provider, SearchResult, SyncOverview, SyncScope, SyncState, SyncStatusKind,
};
use std::sync::Arc;
use tracing::{debug, info, warn};

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub struct MailService {
    pub accounts: Arc<dyn AccountRepository>,
    pub messages: Arc<dyn MessageRepository>,
    pub sync_states: Arc<dyn SyncStateRepository>,
    pub provider: Arc<dyn MailProvider>,
}

impl MailService {
    pub fn new(
        accounts: Arc<dyn AccountRepository>,
        messages: Arc<dyn MessageRepository>,
        sync_states: Arc<dyn SyncStateRepository>,
        provider: Arc<dyn MailProvider>,
    ) -> Self {
        Self {
            accounts,
            messages,
            sync_states,
            provider,
        }
    }

    pub fn is_provider_configured(&self) -> bool {
        self.provider.is_configured()
    }

    pub async fn list_accounts(&self) -> AppResult<Vec<Account>> {
        self.accounts.list().await
    }

    pub async fn get_account(&self, account_id: &AccountId) -> AppResult<Account> {
        self.accounts
            .get_by_id(account_id)
            .await?
            .ok_or_else(|| AppError::AccountNotFound(account_id.to_string()))
    }

    /// Connects a Gmail account using desktop OAuth + PKCE, persists the account record,
    /// and initializes sync checkpoints.
    pub async fn connect_account(&self) -> AppResult<Account> {
        if !self.provider.is_configured() {
            return Err(AppError::NotConfigured(
                "Missing RUSTYMAIL_GOOGLE_CLIENT_ID. Configure it in .env or your environment."
                    .to_string(),
            ));
        }

        let identity = self.provider.connect_account().await?;
        let ts = now_ms();

        let account =
            if let Some(mut existing) = self.accounts.get_by_email(&identity.email).await? {
                existing.updated_at_ms = ts;
                self.accounts.upsert(&existing).await?
            } else {
                let new_account =
                    Account::new(AccountId::generate(), identity.email, Provider::Gmail, ts)?;
                self.accounts.upsert(&new_account).await?
            };

        // Ensure sync state rows exist.
        if self
            .sync_states
            .get(&account.id, SyncScope::Inbox)
            .await?
            .is_none()
        {
            self.sync_states
                .save(&SyncState::initial(
                    account.id.clone(),
                    SyncScope::Inbox,
                    ts,
                ))
                .await?;
        }
        if self
            .sync_states
            .get(&account.id, SyncScope::Archive)
            .await?
            .is_none()
        {
            self.sync_states
                .save(&SyncState::initial(
                    account.id.clone(),
                    SyncScope::Archive,
                    ts,
                ))
                .await?;
        }

        info!(account_id = %account.id, "Connected Gmail account");
        Ok(account)
    }

    pub async fn disconnect_account(&self, account_id: &AccountId) -> AppResult<()> {
        let account = self.get_account(account_id).await?;
        if let Err(err) = self.provider.disconnect_account(&account.email).await {
            warn!(error = %err, "Failed to delete OS keyring credential during disconnect");
        }
        self.accounts.delete(account_id).await?;
        info!(account_id = %account_id, "Disconnected account and removed local cache");
        Ok(())
    }

    pub async fn list_folder(
        &self,
        account_id: &AccountId,
        folder: MailboxFolder,
        limit: usize,
        cursor: Option<PageCursor>,
    ) -> AppResult<MessagePage> {
        let clamped_limit = limit.clamp(1, 200);
        self.messages
            .list_folder(account_id, folder, clamped_limit, cursor.as_ref())
            .await
    }

    async fn ensure_marked_read(&self, account_id: &AccountId, mut message: Message) -> AppResult<Message> {
        if !message.summary.is_read {
            self.messages
                .mark_as_read(account_id, &message.summary.id, now_ms())
                .await?;
            message.summary.is_read = true;
        }
        Ok(message)
    }

    /// Loads a message from SQLite immediately. If the body is missing and `fetch_if_missing`
    /// is true, retrieves the full message from the provider and persists it locally.
    pub async fn get_message(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        fetch_if_missing: bool,
    ) -> AppResult<Message> {
        let message = self
            .messages
            .get_message(account_id, message_id)
            .await?
            .ok_or_else(|| AppError::MessageNotFound(message_id.to_string()))?;

        if message.body.is_some()
            || message.summary.body_state == BodyState::Available
            || !fetch_if_missing
        {
            if let Ok(Some(acc)) = self.accounts.get_by_id(account_id).await {
                self.provider.record_cache_hit(&acc.email).await;
            }
            return self.ensure_marked_read(account_id, message).await;
        }

        let account = self.get_account(account_id).await?;
        if !self.provider.is_configured() {
            return self.ensure_marked_read(account_id, message).await;
        }

        debug!(message_id = %message_id, "Lazily hydrating message body (interactive priority)");
        match self
            .provider
            .get_message_full(
                &account.email,
                &message.summary.provider_message_id,
                RequestPriority::Interactive,
            )
            .await
        {
            Ok(fetched) => {
                let ts = now_ms();
                let updated_summary = self
                    .messages
                    .upsert_fetched(account_id, &fetched, ts)
                    .await?;
                let body = self
                    .messages
                    .save_body(
                        &updated_summary.id,
                        fetched.text_body.as_deref(),
                        fetched.sanitized_html_body.as_deref(),
                        ts,
                    )
                    .await?;
                let final_summary = self
                    .messages
                    .get_message_summary(account_id, &updated_summary.id)
                    .await?
                    .unwrap_or(updated_summary);
                self.ensure_marked_read(
                    account_id,
                    Message {
                        summary: final_summary,
                        body: Some(body),
                    },
                )
                .await
            }
            Err(err) if err.is_offline_or_transient() => {
                warn!(message_id = %message_id, error = %err, "Offline, rate-limited, or transient error fetching body");
                if err.is_rate_limited() {
                    return Err(err);
                }
                self.ensure_marked_read(account_id, message).await
            }
            Err(err) => {
                warn!(message_id = %message_id, error = %err, "Failed to fetch message body");
                let _ = self.messages.mark_body_failed(message_id).await;
                Err(err)
            }
        }
    }

    pub async fn set_message_read(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        is_read: bool,
    ) -> AppResult<()> {
        self.messages
            .set_message_read(account_id, message_id, is_read, now_ms())
            .await
    }

    pub async fn set_message_starred(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        is_starred: bool,
    ) -> AppResult<()> {
        self.messages
            .set_message_starred(account_id, message_id, is_starred, now_ms())
            .await
    }

    pub async fn move_message_folder(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        target: MailboxFolder,
    ) -> AppResult<()> {
        self.messages
            .move_message_folder(account_id, message_id, target, now_ms())
            .await
    }

    pub async fn list_labels(&self, account_id: &AccountId) -> AppResult<Vec<MessageLabel>> {
        self.messages.list_labels(account_id).await
    }

    pub async fn create_label(
        &self,
        account_id: &AccountId,
        name: &str,
        color: Option<&str>,
    ) -> AppResult<MessageLabel> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(mail_domain::DomainError::EmptyIdentifier("label_name").into());
        }
        let chosen_color = color
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| default_label_color(trimmed));
        self.messages
            .create_label(account_id, trimmed, chosen_color, now_ms())
            .await
    }

    pub async fn delete_label(&self, account_id: &AccountId, name: &str) -> AppResult<()> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(mail_domain::DomainError::EmptyIdentifier("label_name").into());
        }
        self.messages
            .delete_label(account_id, trimmed, now_ms())
            .await
    }

    pub async fn set_message_labels(
        &self,
        account_id: &AccountId,
        message_id: &MessageId,
        labels: Vec<String>,
    ) -> AppResult<Vec<String>> {
        self.messages
            .set_message_labels(account_id, message_id, &labels, now_ms())
            .await
    }

    pub async fn search_messages(
        &self,
        account_id: &AccountId,
        query: &str,
        limit: usize,
    ) -> AppResult<SearchResult> {
        let trimmed = query.trim().to_string();
        let total_indexed_messages = self.messages.count_messages(account_id).await?;
        let total_indexed_bodies = self.messages.count_bodies(account_id).await?;
        let archive_state = self.sync_states.get(account_id, SyncScope::Archive).await?;
        let archive_sync_complete = archive_state
            .as_ref()
            .is_some_and(|s| s.status == SyncStatusKind::Completed);

        if trimmed.is_empty() {
            return Ok(SearchResult {
                query: trimmed,
                items: Vec::new(),
                total_indexed_messages,
                total_indexed_bodies,
                archive_sync_complete,
                has_more: false,
            });
        }

        let clamped_limit = limit.clamp(1, 200);
        let (items, has_more) = self
            .messages
            .search(account_id, &trimmed, clamped_limit)
            .await?;

        Ok(SearchResult {
            query: trimmed,
            items,
            total_indexed_messages,
            total_indexed_bodies,
            archive_sync_complete,
            has_more,
        })
    }

    pub async fn get_sync_overview(
        &self,
        account_id: &AccountId,
        is_paused: bool,
        is_offline: bool,
        is_running: bool,
    ) -> AppResult<SyncOverview> {
        let ts = now_ms();
        let inbox = self
            .sync_states
            .get(account_id, SyncScope::Inbox)
            .await?
            .unwrap_or_else(|| SyncState::initial(account_id.clone(), SyncScope::Inbox, ts));
        let archive = self
            .sync_states
            .get(account_id, SyncScope::Archive)
            .await?
            .unwrap_or_else(|| SyncState::initial(account_id.clone(), SyncScope::Archive, ts));
        let indexed_messages = self.messages.count_messages(account_id).await?;
        let hydrated_bodies = self.messages.count_bodies(account_id).await?;

        Ok(SyncOverview {
            account_id: account_id.clone(),
            inbox,
            archive,
            indexed_messages,
            hydrated_bodies,
            is_paused,
            is_offline,
            is_running,
            retry_after_ms: None,
            status_message: None,
        })
    }
}

fn default_label_color(name: &str) -> &'static str {
    const PALETTE: &[&str] = &["violet", "green", "amber", "blue", "rose", "slate"];
    let hash = name
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    PALETTE[hash % PALETTE.len()]
}
