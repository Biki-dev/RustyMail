pub mod client;
pub mod config;
pub mod dto;
pub mod error;
pub mod oauth;
pub mod parser;
pub mod token_store;

pub use client::GoogleGmailProvider;
pub use config::{GoogleOAuthConfig, GMAIL_READONLY_SCOPE};
pub use error::GoogleError;
pub use oauth::{
    build_authorization_url, compute_s256_challenge, generate_oauth_state, generate_pkce_pair,
    parse_oauth_callback_request, PkcePair,
};
pub use parser::{parse_address_list, parse_gmail_message, sanitize_email_html};
pub use token_store::{InMemoryTokenStore, KeyringTokenStore, TokenStore};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::GmailMessageDto;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use mail_application::{AppError, MailProvider};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn test_provider(server: &MockServer, email: &str, refresh_token: &str) -> GoogleGmailProvider {
        let cfg = GoogleOAuthConfig::new("test-client-id", None).with_endpoints(
            format!("{}/auth", server.uri()),
            format!("{}/token", server.uri()),
            server.uri(),
        );
        let store = Arc::new(InMemoryTokenStore::new());
        store
            .set_refresh_token(email, refresh_token)
            .expect("seed refresh token");
        GoogleGmailProvider::new(Some(cfg), store)
    }

    #[test]
    fn pkce_and_state_generation_are_valid() {
        let p1 = generate_pkce_pair();
        let p2 = generate_pkce_pair();
        assert_ne!(p1.verifier, p2.verifier);
        assert_eq!(p1.challenge, compute_s256_challenge(&p1.verifier));
        assert!(!p1.verifier.contains('='));
        assert!(!p1.challenge.contains('='));

        let s1 = generate_oauth_state();
        let s2 = generate_oauth_state();
        assert_ne!(s1, s2);
    }

    #[test]
    fn oauth_callback_validates_state_and_denial() {
        let ok = parse_oauth_callback_request(
            "GET /callback?code=abc123&state=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "expected-state",
        );
        assert_eq!(ok.expect("valid callback"), "abc123");

        let mismatch = parse_oauth_callback_request(
            "GET /callback?code=abc123&state=wrong-state HTTP/1.1\r\n\r\n",
            "expected-state",
        );
        assert!(matches!(mismatch, Err(GoogleError::StateMismatch)));

        let denied = parse_oauth_callback_request(
            "GET /callback?error=access_denied&state=expected-state HTTP/1.1\r\n\r\n",
            "expected-state",
        );
        assert!(matches!(denied, Err(GoogleError::AuthCancelled)));

        let missing_code = parse_oauth_callback_request(
            "GET /callback?state=expected-state HTTP/1.1\r\n\r\n",
            "expected-state",
        );
        assert!(matches!(missing_code, Err(GoogleError::InvalidCallback(_))));
    }

    #[tokio::test]
    async fn oauth_loopback_listener_handles_callback_and_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = tokio::spawn(async move {
            oauth::wait_for_oauth_callback(listener, "s-1", Duration::from_secs(2)).await
        });

        let mut client = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        client
            .write_all(b"GET /callback?code=xyz&state=s-1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .expect("write");
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.expect("read");
        assert!(resp.contains("200 OK"));
        assert_eq!(handle.await.expect("join").expect("code"), "xyz");

        let timeout_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let res =
            oauth::wait_for_oauth_callback(timeout_listener, "s-2", Duration::from_millis(40))
                .await;
        assert!(matches!(res, Err(GoogleError::Timeout)));
    }

    #[tokio::test]
    async fn oauth_token_exchange_works() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok-access",
                "refresh_token": "tok-refresh",
                "expires_in": 3600,
                "token_type": "Bearer"
            })))
            .mount(&server)
            .await;

        let cfg = GoogleOAuthConfig::new("cid", None).with_endpoints(
            format!("{}/auth", server.uri()),
            format!("{}/token", server.uri()),
            server.uri(),
        );
        let http = reqwest::Client::new();
        let tok = oauth::exchange_authorization_code(
            &http,
            &cfg,
            "auth-code",
            "http://127.0.0.1:1234/callback",
            "pkce-verifier",
        )
        .await
        .expect("exchange");
        assert_eq!(tok.access_token, "tok-access");
        assert_eq!(tok.refresh_token.as_deref(), Some("tok-refresh"));
    }

    #[tokio::test]
    async fn gmail_profile_list_metadata_full_and_refresh_on_401() {
        let server = MockServer::start().await;
        let provider = test_provider(&server, "me@gmail.com", "rt-1");

        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "access-1",
                "expires_in": 3600
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/users/me/profile"))
            .and(header("authorization", "Bearer access-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "emailAddress": "Me@Gmail.com"
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/users/me/messages"))
            .and(query_param("maxResults", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "messages": [
                    { "id": "m1", "threadId": "t1" },
                    { "id": "m2", "threadId": "t2" }
                ],
                "nextPageToken": "next-2"
            })))
            .mount(&server)
            .await;

        let encoded = URL_SAFE_NO_PAD.encode(b"Hello from nested multipart!");
        Mock::given(method("GET"))
            .and(path("/users/me/messages/m1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": "m1",
                "threadId": "t1",
                "labelIds": ["INBOX", "UNREAD", "STARRED"],
                "snippet": "Hello from nested...",
                "internalDate": "1700000000000",
                "payload": {
                    "mimeType": "multipart/mixed",
                    "headers": [
                        { "name": "From", "value": "\"Smith, Alice\" <alice@example.com>" },
                        { "name": "To", "value": "me@gmail.com, Bob <bob@example.com>" },
                        { "name": "Subject", "value": "RustyMail Test" }
                    ],
                    "parts": [
                        {
                            "mimeType": "multipart/alternative",
                            "parts": [
                                {
                                    "mimeType": "text/plain",
                                    "body": { "data": encoded }
                                }
                            ]
                        },
                        {
                            "filename": "report.pdf",
                            "mimeType": "application/pdf",
                            "body": { "attachmentId": "att-1", "size": 4096 }
                        }
                    ]
                }
            })))
            .mount(&server)
            .await;

        let email = provider
            .get_profile_email("me@gmail.com")
            .await
            .expect("profile");
        assert_eq!(email, "me@gmail.com");

        let list = provider
            .list_message_ids(
                "me@gmail.com",
                &["INBOX"],
                None,
                false,
                None,
                50,
                mail_application::RequestPriority::Background,
            )
            .await
            .expect("list");
        assert_eq!(list.provider_message_ids, vec!["m1", "m2"]);
        assert_eq!(list.next_page_token.as_deref(), Some("next-2"));

        let full = provider
            .get_message_full(
                "me@gmail.com",
                "m1",
                mail_application::RequestPriority::Interactive,
            )
            .await
            .expect("full");
        assert_eq!(full.sender.name.as_deref(), Some("Smith, Alice"));
        assert_eq!(full.sender.email, "alice@example.com");
        assert_eq!(full.recipients.len(), 2);
        assert!(!full.is_read);
        assert!(full.is_starred);
        assert_eq!(
            full.text_body.as_deref(),
            Some("Hello from nested multipart!")
        );
        assert_eq!(full.attachments.len(), 1);
        assert_eq!(full.attachments[0].filename, "report.pdf");
    }

    #[tokio::test]
    async fn gmail_handles_429_5xx_401_and_invalid_json() {
        let server = MockServer::start().await;
        let provider = test_provider(&server, "me@gmail.com", "rt-1");

        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok",
                "expires_in": 3600
            })))
            .mount(&server)
            .await;

        // 429
        Mock::given(method("GET"))
            .and(path("/users/me/messages/rate"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "7"))
            .mount(&server)
            .await;
        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "rate",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::RateLimited {
                retry_after_secs: Some(7),
                ..
            }
        ));

        // 503
        Mock::given(method("GET"))
            .and(path("/users/me/messages/srv"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "srv",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::TransientProvider(_)));

        // Invalid JSON
        Mock::given(method("GET"))
            .and(path("/users/me/messages/bad"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not-json"))
            .mount(&server)
            .await;
        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "bad",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Provider(_)));

        // 401 -> refresh -> 401 -> AuthRequired
        Mock::given(method("GET"))
            .and(path("/users/me/messages/unauth"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "unauth",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::AuthRequired(_)));
    }

    #[test]
    fn html_sanitizer_blocks_scripts_handlers_and_remote_images() {
        let dirty = r#"<p onclick="alert(1)">Hi <script>evil()</script><img src="https://tracker.evil/p.png"><a href="javascript:alert(2)">bad</a><a href="https://example.com">ok</a></p>"#;
        let clean = sanitize_email_html(dirty);
        assert!(!clean.contains("<script"));
        assert!(!clean.contains("onclick"));
        assert!(!clean.contains("<img"));
        assert!(!clean.contains("tracker.evil"));
        assert!(!clean.contains("javascript:"));
        assert!(clean.contains("https://example.com"));
    }

    #[test]
    fn parser_handles_html_only_and_missing_headers() {
        let html = URL_SAFE_NO_PAD.encode(b"<div><p>Only HTML body</p><script>x()</script></div>");
        let dto: GmailMessageDto = serde_json::from_value(serde_json::json!({
            "id": "h1",
            "threadId": "th1",
            "payload": {
                "mimeType": "text/html",
                "body": { "data": html }
            }
        }))
        .expect("dto");

        let parsed = parse_gmail_message(dto, true);
        assert_eq!(parsed.subject, "");
        assert!(parsed
            .text_body
            .as_deref()
            .unwrap_or("")
            .contains("Only HTML body"));
        assert!(!parsed
            .sanitized_html_body
            .as_deref()
            .unwrap_or("")
            .contains("<script"));
    }

    #[tokio::test]
    async fn gmail_metadata_uses_metadata_format_and_required_headers() {
        let server = MockServer::start().await;
        let provider = test_provider(&server, "me@gmail.com", "rt-1");

        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok",
                "expires_in": 3600
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/users/me/messages/meta-1"))
            .and(wiremock::matchers::query_param("format", "metadata"))
            .and(wiremock::matchers::query_param("metadataHeaders", "From"))
            .and(wiremock::matchers::query_param("metadataHeaders", "To"))
            .and(wiremock::matchers::query_param("metadataHeaders", "Cc"))
            .and(wiremock::matchers::query_param("metadataHeaders", "Subject"))
            .and(wiremock::matchers::query_param("metadataHeaders", "Date"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": "meta-1",
                "threadId": "th-1",
                "snippet": "Only metadata",
                "labelIds": ["INBOX"],
                "internalDate": "1700000000000",
                "payload": {
                    "headers": [
                        { "name": "From", "value": "alice@example.com" },
                        { "name": "Subject", "value": "Metadata Only" }
                    ]
                }
            })))
            .mount(&server)
            .await;

        let msg = provider
            .get_message_metadata(
                "me@gmail.com",
                "meta-1",
                mail_application::RequestPriority::Interactive,
            )
            .await
            .expect("metadata");
        assert!(!msg.body_loaded);
        assert!(msg.text_body.is_none());
        assert_eq!(msg.subject, "Metadata Only");
    }

    #[tokio::test]
    async fn gmail_distinguishes_403_quota_from_403_permission_errors() {
        let server = MockServer::start().await;
        let provider = test_provider(&server, "me@gmail.com", "rt-1");

        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "tok",
                "expires_in": 3600
            })))
            .mount(&server)
            .await;

        // 403 rateLimitExceeded -> RateLimited
        Mock::given(method("GET"))
            .and(path("/users/me/messages/q1"))
            .respond_with(
                ResponseTemplate::new(403)
                    .insert_header("Retry-After", "5")
                    .set_body_json(serde_json::json!({
                        "error": {
                            "code": 403,
                            "message": "Quota exceeded for quota metric 'Total Query Cost'",
                            "errors": [{ "reason": "rateLimitExceeded" }]
                        }
                    })),
            )
            .mount(&server)
            .await;

        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "q1",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::RateLimited {
                retry_after_secs: Some(5),
                reason: Some(ref r),
            } if r == "rateLimitExceeded"
        ));

        // 403 userRateLimitExceeded -> RateLimited
        Mock::given(method("GET"))
            .and(path("/users/me/messages/q2"))
            .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "error": {
                    "code": 403,
                    "message": "User-rate limit exceeded.",
                    "errors": [{ "reason": "userRateLimitExceeded" }]
                }
            })))
            .mount(&server)
            .await;

        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "q2",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::RateLimited { .. }));

        // 403 insufficientPermissions -> PermissionDenied (NOT RateLimited)
        Mock::given(method("GET"))
            .and(path("/users/me/messages/perm1"))
            .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "error": {
                    "code": 403,
                    "message": "Request had insufficient authentication scopes.",
                    "errors": [{ "reason": "insufficientPermissions" }]
                }
            })))
            .mount(&server)
            .await;

        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "perm1",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::PermissionDenied(_)));
        assert!(!err.is_rate_limited());

        // 403 domainPolicy -> PermissionDenied (NOT RateLimited)
        Mock::given(method("GET"))
            .and(path("/users/me/messages/dom1"))
            .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "error": {
                    "code": 403,
                    "message": "Blocked by domain policy.",
                    "errors": [{ "reason": "domainPolicy" }]
                }
            })))
            .mount(&server)
            .await;

        let err = provider
            .get_message_metadata(
                "me@gmail.com",
                "dom1",
                mail_application::RequestPriority::Background,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::PermissionDenied(_)));
    }
}
