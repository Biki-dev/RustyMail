use crate::config::GoogleOAuthConfig;
use crate::dto::{GmailApiErrorEnvelope, GmailMessageDto, GmailMessageListDto, GmailProfileDto};
use crate::error::GoogleError;
use crate::oauth::{refresh_access_token, run_desktop_oauth_flow};
use crate::parser::parse_gmail_message;
use crate::token_store::{KeyringTokenStore, TokenStore};
use async_trait::async_trait;
use chrono::Utc;
use mail_application::{
    AccountQuotaScheduler, AppResult, ConnectedIdentity, MailProvider, MessageIdPage,
    QuotaBudgetConfig, QuotaMetricsSnapshot, RequestPriority,
};
use mail_domain::FetchedMessage;
use reqwest::{Response, StatusCode};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Mutex, RwLock};
use tracing::{debug, info, warn};

const METADATA_HEADERS: &[&str] = &["From", "To", "Cc", "Subject", "Date"];

#[derive(Debug, Clone)]
struct CachedAccessToken {
    token: String,
    expires_at_secs: i64,
}

impl CachedAccessToken {
    fn is_valid(&self) -> bool {
        // Keep a 60-second safety margin before expiry.
        self.expires_at_secs > Utc::now().timestamp() + 60
    }
}

type InFlightMap = HashMap<String, watch::Receiver<Option<Result<FetchedMessage, String>>>>;

pub struct GoogleGmailProvider {
    config: Option<GoogleOAuthConfig>,
    http: reqwest::Client,
    token_store: Arc<dyn TokenStore>,
    access_tokens: RwLock<HashMap<String, CachedAccessToken>>,
    quota: Arc<AccountQuotaScheduler>,
    in_flight: Arc<Mutex<InFlightMap>>,
}

impl GoogleGmailProvider {
    pub fn from_env() -> Self {
        Self::new(GoogleOAuthConfig::from_env(), Arc::new(KeyringTokenStore))
    }

    pub fn new(config: Option<GoogleOAuthConfig>, token_store: Arc<dyn TokenStore>) -> Self {
        Self::with_quota_scheduler(
            config,
            token_store,
            Arc::new(AccountQuotaScheduler::new(QuotaBudgetConfig::default())),
        )
    }

    pub fn with_quota_scheduler(
        config: Option<GoogleOAuthConfig>,
        token_store: Arc<dyn TokenStore>,
        quota: Arc<AccountQuotaScheduler>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            config,
            http,
            token_store,
            access_tokens: RwLock::new(HashMap::new()),
            quota,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn deduplicate_message_fetch<F, Fut>(
        &self,
        email: &str,
        req_key: String,
        f: F,
    ) -> AppResult<FetchedMessage>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = AppResult<FetchedMessage>>,
    {
        let full_key = format!("{}:{req_key}", email.trim().to_lowercase());
        let tx_opt = {
            let mut map = self.in_flight.lock().await;
            if let Some(mut rx) = map.get(&full_key).cloned() {
                drop(map);
                self.quota.record_duplicate_avoided(email).await;
                debug!(request_key = %req_key, "Coalesced duplicate in-flight Gmail request");
                loop {
                    if let Some(res) = rx.borrow().clone() {
                        return res.map_err(mail_application::AppError::Provider);
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
                return Err(mail_application::AppError::TransientProvider(
                    "in-flight request closed".into(),
                ));
            }
            let (tx, rx) = watch::channel(None);
            map.insert(full_key.clone(), rx);
            tx
        };

        let result = f().await;
        let broadcast_val = match &result {
            Ok(msg) => Ok(msg.clone()),
            Err(err) => Err(err.to_string()),
        };
        let _ = tx_opt.send(Some(broadcast_val));
        self.in_flight.lock().await.remove(&full_key);
        result
    }

    pub fn quota_scheduler(&self) -> Arc<AccountQuotaScheduler> {
        self.quota.clone()
    }

    fn require_config(&self) -> Result<&GoogleOAuthConfig, GoogleError> {
        self.config.as_ref().ok_or(GoogleError::MissingClientId)
    }

    async fn get_access_token(
        &self,
        email: &str,
        force_refresh: bool,
    ) -> Result<String, GoogleError> {
        let normalized = email.trim().to_lowercase();
        if !force_refresh {
            let guard = self.access_tokens.read().await;
            if let Some(cached) = guard.get(&normalized) {
                if cached.is_valid() {
                    return Ok(cached.token.clone());
                }
            }
        }

        let config = self.require_config()?;
        let refresh_token = self
            .token_store
            .get_refresh_token(&normalized)?
            .ok_or(GoogleError::RefreshTokenUnavailable)?;

        let refreshed = refresh_access_token(&self.http, config, &refresh_token).await?;

        // Rotate refresh token if Google returned a new one.
        if let Some(new_rt) = refreshed.refresh_token.as_deref() {
            if !new_rt.trim().is_empty() {
                self.token_store.set_refresh_token(&normalized, new_rt)?;
            }
        }

        let expires_at = Utc::now().timestamp() + refreshed.expires_in.max(60);
        let mut guard = self.access_tokens.write().await;
        guard.insert(
            normalized,
            CachedAccessToken {
                token: refreshed.access_token.clone(),
                expires_at_secs: expires_at,
            },
        );
        Ok(refreshed.access_token)
    }

    async fn send_authorized_get(
        &self,
        email: &str,
        url: &str,
        query: &[(&str, String)],
        method: &'static str,
        format: &'static str,
        quota_cost: u32,
        priority: RequestPriority,
    ) -> Result<Response, GoogleError> {
        let (waited, snap) = self.quota.acquire(email, quota_cost, priority).await;
        let started = Instant::now();

        let token = self.get_access_token(email, false).await?;
        let resp = self
            .http
            .get(url)
            .bearer_auth(&token)
            .query(query)
            .send()
            .await
            .map_err(|e| GoogleError::Network(e.to_string()))?;

        // Refresh expired access token ONCE on 401 and retry.
        let final_resp = if resp.status() == StatusCode::UNAUTHORIZED {
            self.quota.record_retry(email).await;
            let refreshed = self.get_access_token(email, true).await?;
            self.http
                .get(url)
                .bearer_auth(&refreshed)
                .query(query)
                .send()
                .await
                .map_err(|e| GoogleError::Network(e.to_string()))?
        } else {
            resp
        };

        let status = final_resp.status().as_u16();
        let duration_ms = started.elapsed().as_millis() as u64;
        let waited_ms = waited.as_millis() as u64;

        info!(
            api_method = method,
            format,
            status,
            duration_ms,
            quota_waited_ms = waited_ms,
            quota_cost,
            requests_per_min = snap.requests_per_min,
            units_per_min = snap.units_per_min,
            waiting_requests = snap.waiting_requests,
            cache_hits = snap.cache_hits,
            duplicates_avoided = snap.duplicates_avoided,
            retries = snap.retries,
            rate_limit_errors = snap.rate_limit_errors,
            "Gmail API request completed"
        );

        Ok(final_resp)
    }

    async fn parse_json_or_error<T: serde::de::DeserializeOwned>(
        &self,
        email: &str,
        resp: Response,
    ) -> Result<T, GoogleError> {
        let status = resp.status();
        let retry_after_secs = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());

        let text = resp
            .text()
            .await
            .map_err(|e| GoogleError::Network(e.to_string()))?;

        if status.is_success() {
            return serde_json::from_str::<T>(&text)
                .map_err(|e| GoogleError::InvalidResponse(e.to_string()));
        }

        let err = classify_gmail_error(status, retry_after_secs, &text);
        if let GoogleError::RateLimited {
            retry_after_secs: ra,
            ref reason,
        } = err
        {
            let cooldown = Duration::from_secs(ra.unwrap_or(2).max(1));
            self.quota.record_rate_limit(email, cooldown).await;
            let snap = self.quota.snapshot(email).await;
            warn!(
                status = status.as_u16(),
                reason = ?reason,
                retry_after_secs = ?ra,
                rate_limit_errors = snap.rate_limit_errors,
                units_per_min = snap.units_per_min,
                "Gmail API rate limit / quota error encountered"
            );
        }
        Err(err)
    }

    async fn fetch_profile_with_token(&self, access_token: &str) -> Result<String, GoogleError> {
        let config = self.require_config()?;
        let url = format!(
            "{}/users/me/profile",
            config.api_base_url.trim_end_matches('/')
        );
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| GoogleError::Network(e.to_string()))?;
        let status = resp.status();
        let retry_after_secs = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let text = resp
            .text()
            .await
            .map_err(|e| GoogleError::Network(e.to_string()))?;
        if !status.is_success() {
            return Err(classify_gmail_error(status, retry_after_secs, &text));
        }
        let profile: GmailProfileDto =
            serde_json::from_str(&text).map_err(|e| GoogleError::InvalidResponse(e.to_string()))?;
        Ok(profile.email_address.trim().to_lowercase())
    }
}

/// Inspects structured Gmail API error responses (HTTP status, `errors[].reason`,
/// `status`, and `message`) to distinguish quota limits from permanent permission errors.
pub fn classify_gmail_error(
    status: StatusCode,
    retry_after_secs: Option<u64>,
    body_text: &str,
) -> GoogleError {
    let code = status.as_u16();
    let parsed = serde_json::from_str::<GmailApiErrorEnvelope>(body_text)
        .ok()
        .and_then(|env| env.error);

    let api_msg = parsed
        .as_ref()
        .and_then(|e| e.message.clone())
        .unwrap_or_default();
    let reason = parsed
        .as_ref()
        .and_then(|e| e.errors.first())
        .and_then(|item| item.reason.clone());
    let reason_lower = reason.as_deref().unwrap_or("").to_ascii_lowercase();
    let msg_lower = api_msg.to_ascii_lowercase();

    match status {
        StatusCode::UNAUTHORIZED => GoogleError::Unauthorized,
        StatusCode::TOO_MANY_REQUESTS => GoogleError::RateLimited {
            retry_after_secs,
            reason: reason.or_else(|| Some("rateLimitExceeded".to_string())),
        },
        StatusCode::FORBIDDEN => {
            let is_quota = matches!(
                reason_lower.as_str(),
                "ratelimitexceeded" | "userratelimitexceeded" | "quotaexceeded"
            ) || msg_lower.contains("quota exceeded")
                || msg_lower.contains("total query cost")
                || msg_lower.contains("units per minute")
                || msg_lower.contains("rate limit");

            if is_quota {
                GoogleError::RateLimited {
                    retry_after_secs,
                    reason: reason.or_else(|| Some("userRateLimitExceeded".to_string())),
                }
            } else {
                GoogleError::PermissionDenied {
                    reason,
                    message: if api_msg.is_empty() {
                        "HTTP 403 Forbidden".to_string()
                    } else {
                        api_msg
                    },
                }
            }
        }
        s if s.is_server_error() => GoogleError::ServerError { status: code },
        StatusCode::BAD_REQUEST
            if msg_lower.contains("pagetoken") || msg_lower.contains("page token") =>
        {
            GoogleError::InvalidPageToken
        }
        _ => GoogleError::Api {
            status: code,
            message: if api_msg.is_empty() {
                format!("HTTP {code}")
            } else {
                api_msg
            },
        },
    }
}

#[async_trait]
impl MailProvider for GoogleGmailProvider {
    fn is_configured(&self) -> bool {
        self.config.is_some()
    }

    async fn connect_account(&self) -> AppResult<ConnectedIdentity> {
        let config = self.require_config()?;
        let token_resp = run_desktop_oauth_flow(&self.http, config).await?;
        let email = self
            .fetch_profile_with_token(&token_resp.access_token)
            .await?;

        if let Some(refresh_token) = token_resp.refresh_token.as_deref() {
            if !refresh_token.trim().is_empty() {
                self.token_store.set_refresh_token(&email, refresh_token)?;
            }
        }

        let expires_at = Utc::now().timestamp() + token_resp.expires_in.max(60);
        let mut guard = self.access_tokens.write().await;
        guard.insert(
            email.clone(),
            CachedAccessToken {
                token: token_resp.access_token,
                expires_at_secs: expires_at,
            },
        );

        Ok(ConnectedIdentity { email })
    }

    async fn disconnect_account(&self, email: &str) -> AppResult<()> {
        let normalized = email.trim().to_lowercase();
        {
            let mut guard = self.access_tokens.write().await;
            guard.remove(&normalized);
        }
        self.token_store.delete_refresh_token(&normalized)?;
        Ok(())
    }

    async fn has_credentials(&self, email: &str) -> AppResult<bool> {
        let token = self.token_store.get_refresh_token(email)?;
        Ok(token.is_some())
    }

    async fn get_profile_email(&self, email: &str) -> AppResult<String> {
        let config = self.require_config()?;
        let url = format!(
            "{}/users/me/profile",
            config.api_base_url.trim_end_matches('/')
        );
        let cost = self.quota.costs().get_profile;
        let resp = self
            .send_authorized_get(
                email,
                &url,
                &[],
                "users.getProfile",
                "profile",
                cost,
                RequestPriority::Interactive,
            )
            .await?;
        let profile: GmailProfileDto = self.parse_json_or_error(email, resp).await?;
        Ok(profile.email_address.trim().to_lowercase())
    }

    async fn list_message_ids(
        &self,
        email: &str,
        label_ids: &[&str],
        query: Option<&str>,
        include_spam_trash: bool,
        page_token: Option<&str>,
        max_results: u32,
        priority: RequestPriority,
    ) -> AppResult<MessageIdPage> {
        let config = self.require_config()?;
        let url = format!(
            "{}/users/me/messages",
            config.api_base_url.trim_end_matches('/')
        );

        let mut params: Vec<(&str, String)> = vec![
            ("maxResults", max_results.clamp(1, 500).to_string()),
            ("includeSpamTrash", include_spam_trash.to_string()),
        ];
        for label in label_ids {
            params.push(("labelIds", (*label).to_string()));
        }
        if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            params.push(("q", q.to_string()));
        }
        if let Some(tok) = page_token.filter(|s| !s.trim().is_empty()) {
            params.push(("pageToken", tok.to_string()));
        }

        let cost = self.quota.costs().list_messages;
        let resp = self
            .send_authorized_get(
                email,
                &url,
                &params,
                "users.messages.list",
                "ids",
                cost,
                priority,
            )
            .await?;
        let list: GmailMessageListDto = self.parse_json_or_error(email, resp).await?;
        let provider_message_ids = list
            .messages
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.id)
            .collect();

        Ok(MessageIdPage {
            provider_message_ids,
            next_page_token: list.next_page_token,
        })
    }

    async fn get_message_metadata(
        &self,
        email: &str,
        provider_message_id: &str,
        priority: RequestPriority,
    ) -> AppResult<FetchedMessage> {
        let req_key = format!("metadata:{provider_message_id}");
        self.deduplicate_message_fetch(email, req_key, || async {
            let config = self.require_config()?;
            let url = format!(
                "{}/users/me/messages/{}",
                config.api_base_url.trim_end_matches('/'),
                url::form_urlencoded::byte_serialize(provider_message_id.as_bytes())
                    .collect::<String>()
            );
            let mut params: Vec<(&str, String)> = vec![("format", "metadata".to_string())];
            for h in METADATA_HEADERS {
                params.push(("metadataHeaders", (*h).to_string()));
            }

            let cost = self.quota.costs().get_metadata;
            let resp = self
                .send_authorized_get(
                    email,
                    &url,
                    &params,
                    "users.messages.get",
                    "metadata",
                    cost,
                    priority,
                )
                .await?;
            let dto: GmailMessageDto = self.parse_json_or_error(email, resp).await?;
            Ok(parse_gmail_message(dto, false))
        })
        .await
    }

    async fn get_message_full(
        &self,
        email: &str,
        provider_message_id: &str,
        priority: RequestPriority,
    ) -> AppResult<FetchedMessage> {
        let req_key = format!("full:{provider_message_id}");
        self.deduplicate_message_fetch(email, req_key, || async {
            let config = self.require_config()?;
            let url = format!(
                "{}/users/me/messages/{}",
                config.api_base_url.trim_end_matches('/'),
                url::form_urlencoded::byte_serialize(provider_message_id.as_bytes())
                    .collect::<String>()
            );
            let params: Vec<(&str, String)> = vec![("format", "full".to_string())];

            let cost = self.quota.costs().get_full;
            let resp = self
                .send_authorized_get(
                    email,
                    &url,
                    &params,
                    "users.messages.get",
                    "full",
                    cost,
                    priority,
                )
                .await?;
            let dto: GmailMessageDto = self.parse_json_or_error(email, resp).await?;
            Ok(parse_gmail_message(dto, true))
        })
        .await
    }

    async fn quota_metrics(&self, email: &str) -> QuotaMetricsSnapshot {
        self.quota.snapshot(email).await
    }

    async fn record_cache_hit(&self, email: &str) {
        self.quota.record_cache_hit(email).await;
    }
}
