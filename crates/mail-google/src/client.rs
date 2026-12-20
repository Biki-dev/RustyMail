use crate::config::GoogleOAuthConfig;
use crate::dto::{GmailApiErrorEnvelope, GmailMessageDto, GmailMessageListDto, GmailProfileDto};
use crate::error::GoogleError;
use crate::oauth::{refresh_access_token, run_desktop_oauth_flow};
use crate::parser::parse_gmail_message;
use crate::token_store::{KeyringTokenStore, TokenStore};
use async_trait::async_trait;
use chrono::Utc;
use mail_application::{AppResult, ConnectedIdentity, MailProvider, MessageIdPage};
use mail_domain::FetchedMessage;
use reqwest::{Response, StatusCode};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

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

pub struct GoogleGmailProvider {
    config: Option<GoogleOAuthConfig>,
    http: reqwest::Client,
    token_store: Arc<dyn TokenStore>,
    access_tokens: RwLock<HashMap<String, CachedAccessToken>>,
}

impl GoogleGmailProvider {
    pub fn from_env() -> Self {
        Self::new(GoogleOAuthConfig::from_env(), Arc::new(KeyringTokenStore))
    }

    pub fn new(config: Option<GoogleOAuthConfig>, token_store: Arc<dyn TokenStore>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            config,
            http,
            token_store,
            access_tokens: RwLock::new(HashMap::new()),
        }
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
    ) -> Result<Response, GoogleError> {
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
        if resp.status() == StatusCode::UNAUTHORIZED {
            let refreshed = self.get_access_token(email, true).await?;
            let retry_resp = self
                .http
                .get(url)
                .bearer_auth(&refreshed)
                .query(query)
                .send()
                .await
                .map_err(|e| GoogleError::Network(e.to_string()))?;
            return Ok(retry_resp);
        }

        Ok(resp)
    }

    async fn parse_json_or_error<T: serde::de::DeserializeOwned>(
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

        let code = status.as_u16();
        let api_msg = serde_json::from_str::<GmailApiErrorEnvelope>(&text)
            .ok()
            .and_then(|env| env.error)
            .and_then(|e| e.message)
            .unwrap_or_default();

        match status {
            StatusCode::UNAUTHORIZED => Err(GoogleError::Unauthorized),
            StatusCode::TOO_MANY_REQUESTS => Err(GoogleError::RateLimited { retry_after_secs }),
            s if s.is_server_error() => Err(GoogleError::ServerError { status: code }),
            StatusCode::BAD_REQUEST
                if api_msg.to_ascii_lowercase().contains("pagetoken")
                    || api_msg.to_ascii_lowercase().contains("page token") =>
            {
                Err(GoogleError::InvalidPageToken)
            }
            _ => Err(GoogleError::Api {
                status: code,
                message: if api_msg.is_empty() {
                    format!("HTTP {code}")
                } else {
                    api_msg
                },
            }),
        }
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
        let profile: GmailProfileDto = Self::parse_json_or_error(resp).await?;
        Ok(profile.email_address.trim().to_lowercase())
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
        let resp = self.send_authorized_get(email, &url, &[]).await?;
        let profile: GmailProfileDto = Self::parse_json_or_error(resp).await?;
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

        let resp = self.send_authorized_get(email, &url, &params).await?;
        let list: GmailMessageListDto = Self::parse_json_or_error(resp).await?;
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
    ) -> AppResult<FetchedMessage> {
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

        let resp = self.send_authorized_get(email, &url, &params).await?;
        let dto: GmailMessageDto = Self::parse_json_or_error(resp).await?;
        Ok(parse_gmail_message(dto, false))
    }

    async fn get_message_full(
        &self,
        email: &str,
        provider_message_id: &str,
    ) -> AppResult<FetchedMessage> {
        let config = self.require_config()?;
        let url = format!(
            "{}/users/me/messages/{}",
            config.api_base_url.trim_end_matches('/'),
            url::form_urlencoded::byte_serialize(provider_message_id.as_bytes())
                .collect::<String>()
        );
        let params: Vec<(&str, String)> = vec![("format", "full".to_string())];

        let resp = self.send_authorized_get(email, &url, &params).await?;
        let dto: GmailMessageDto = Self::parse_json_or_error(resp).await?;
        Ok(parse_gmail_message(dto, true))
    }
}
