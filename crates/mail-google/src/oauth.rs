use crate::config::GoogleOAuthConfig;
use crate::error::GoogleError;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

#[derive(Debug, Clone)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: i64,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OAuthErrorResponse {
    error: Option<String>,
    error_description: Option<String>,
}

/// Generates a cryptographically secure PKCE verifier and its S256 challenge.
pub fn generate_pkce_pair() -> PkcePair {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = compute_s256_challenge(&verifier);
    PkcePair {
        verifier,
        challenge,
    }
}

pub fn compute_s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub fn generate_oauth_state() -> String {
    let mut bytes = [0u8; 24];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn build_authorization_url(
    config: &GoogleOAuthConfig,
    redirect_uri: &str,
    pkce: &PkcePair,
    state: &str,
) -> Result<String, GoogleError> {
    let mut url =
        Url::parse(&config.auth_url).map_err(|e| GoogleError::InvalidCallback(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", &config.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", &config.scope)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    Ok(url.to_string())
}

/// Parses an HTTP loopback GET request target and validates the OAuth `state`.
/// Returns the authorization code on success.
pub fn parse_oauth_callback_request(
    raw_request: &str,
    expected_state: &str,
) -> Result<String, GoogleError> {
    let first_line = raw_request
        .lines()
        .next()
        .ok_or_else(|| GoogleError::InvalidCallback("empty request".into()))?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    if method != "GET" || target.is_empty() {
        return Err(GoogleError::InvalidCallback("expected GET request".into()));
    }

    let parsed = Url::parse(&format!("http://127.0.0.1{target}"))
        .map_err(|e| GoogleError::InvalidCallback(e.to_string()))?;

    let params: HashMap<String, String> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if let Some(err) = params.get("error") {
        if err == "access_denied" {
            return Err(GoogleError::AuthCancelled);
        }
        return Err(GoogleError::InvalidCallback(format!(
            "provider error: {err}"
        )));
    }

    let returned_state = params
        .get("state")
        .ok_or_else(|| GoogleError::InvalidCallback("missing state parameter".into()))?;

    if !constant_time_eq(returned_state.as_bytes(), expected_state.as_bytes()) {
        return Err(GoogleError::StateMismatch);
    }

    let code = params
        .get("code")
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| GoogleError::InvalidCallback("missing authorization code".into()))?;

    Ok(code.clone())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Runs the loopback HTTP listener, opens the OS browser, validates the callback,
/// and exchanges the authorization code for tokens.
pub async fn run_desktop_oauth_flow(
    http: &reqwest::Client,
    config: &GoogleOAuthConfig,
) -> Result<TokenResponse, GoogleError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let local_addr = listener.local_addr()?;
    let redirect_uri = format!("http://127.0.0.1:{}/callback", local_addr.port());

    let pkce = generate_pkce_pair();
    let state = generate_oauth_state();
    let auth_url = build_authorization_url(config, &redirect_uri, &pkce, &state)?;

    // SECURITY: Never log the complete authorization URL.
    tracing::info!("Opening system browser for Google OAuth sign-in");
    open::that_detached(&auth_url).map_err(|e| GoogleError::BrowserOpen(e.to_string()))?;

    let code = wait_for_oauth_callback(
        listener,
        &state,
        Duration::from_secs(config.oauth_timeout_secs),
    )
    .await?;

    exchange_authorization_code(http, config, &code, &redirect_uri, &pkce.verifier).await
}

pub async fn wait_for_oauth_callback(
    listener: TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, GoogleError> {
    let result = tokio::time::timeout(timeout, async move {
        loop {
            let (mut stream, _) = listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let read_len = stream.read(&mut buf).await?;
            if read_len == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..read_len]);

            // Ignore favicon requests from browsers.
            if req.starts_with("GET /favicon.ico ") {
                let _ = stream
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
                continue;
            }

            let parsed = parse_oauth_callback_request(&req, expected_state);
            let (status_line, body) = match &parsed {
                Ok(_) => (
                    "200 OK",
                    "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;padding:48px;text-align:center\"><h2>RustyMail connected</h2><p>Authentication succeeded. You may close this browser tab and return to RustyMail.</p></body></html>",
                ),
                Err(_) => (
                    "400 Bad Request",
                    "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;padding:48px;text-align:center\"><h2>Sign-in not completed</h2><p>You may close this tab and try again in RustyMail.</p></body></html>",
                ),
            };
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.flush().await;
            return parsed;
        }
    })
    .await;

    match result {
        Ok(inner) => inner,
        Err(_) => Err(GoogleError::Timeout),
    }
}

pub async fn exchange_authorization_code(
    http: &reqwest::Client,
    config: &GoogleOAuthConfig,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> Result<TokenResponse, GoogleError> {
    let mut form: Vec<(&str, &str)> = vec![
        ("client_id", &config.client_id),
        ("code", code),
        ("code_verifier", code_verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect_uri),
    ];
    if let Some(secret) = config.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }

    let resp = http
        .post(&config.token_url)
        .form(&form)
        .send()
        .await
        .map_err(|e| GoogleError::Network(e.to_string()))?;

    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| GoogleError::Network(e.to_string()))?;

    if !status.is_success() {
        let parsed_err = serde_json::from_str::<OAuthErrorResponse>(&text).ok();
        let detail = parsed_err
            .as_ref()
            .and_then(|e| e.error_description.as_deref().or(e.error.as_deref()))
            .unwrap_or("token exchange failed");
        return Err(GoogleError::Api {
            status: status.as_u16(),
            message: detail.to_string(),
        });
    }

    serde_json::from_str::<TokenResponse>(&text)
        .map_err(|e| GoogleError::InvalidResponse(e.to_string()))
}

pub async fn refresh_access_token(
    http: &reqwest::Client,
    config: &GoogleOAuthConfig,
    refresh_token: &str,
) -> Result<TokenResponse, GoogleError> {
    let mut form: Vec<(&str, &str)> = vec![
        ("client_id", &config.client_id),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ];
    if let Some(secret) = config.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }

    let resp = http
        .post(&config.token_url)
        .form(&form)
        .send()
        .await
        .map_err(|e| GoogleError::Network(e.to_string()))?;

    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| GoogleError::Network(e.to_string()))?;

    if !status.is_success() {
        let parsed_err = serde_json::from_str::<OAuthErrorResponse>(&text).ok();
        if parsed_err
            .as_ref()
            .and_then(|e| e.error.as_deref())
            .is_some_and(|code| code == "invalid_grant")
            || status.as_u16() == 401
        {
            return Err(GoogleError::RefreshTokenUnavailable);
        }
        let detail = parsed_err
            .as_ref()
            .and_then(|e| e.error_description.as_deref().or(e.error.as_deref()))
            .unwrap_or("token refresh failed");
        return Err(GoogleError::Api {
            status: status.as_u16(),
            message: detail.to_string(),
        });
    }

    serde_json::from_str::<TokenResponse>(&text)
        .map_err(|e| GoogleError::InvalidResponse(e.to_string()))
}
