use crate::dto::{GmailHeaderDto, GmailMessageDto, GmailMessagePartDto};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use mail_domain::{AttachmentMetadata, EmailAddress, FetchedMessage, Recipient, RecipientKind};
use std::collections::HashSet;

const MAX_BODY_BYTES: usize = 2 * 1024 * 1024; // 2 MiB guard

pub fn parse_gmail_message(dto: GmailMessageDto, body_loaded: bool) -> FetchedMessage {
    let headers = dto
        .payload
        .as_ref()
        .and_then(|p| p.headers.as_deref())
        .unwrap_or(&[]);

    let from_raw = find_header(headers, "From").unwrap_or("");
    let to_raw = find_header(headers, "To").unwrap_or("");
    let cc_raw = find_header(headers, "Cc").unwrap_or("");
    let subject = find_header(headers, "Subject")
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let sender = parse_address_list(from_raw)
        .into_iter()
        .next()
        .unwrap_or_else(|| EmailAddress::new(None, ""));

    let mut recipients = Vec::new();
    for addr in parse_address_list(to_raw) {
        recipients.push(Recipient {
            kind: RecipientKind::To,
            address: addr,
        });
    }
    for addr in parse_address_list(cc_raw) {
        recipients.push(Recipient {
            kind: RecipientKind::Cc,
            address: addr,
        });
    }

    let internal_date_ms = dto
        .internal_date
        .as_deref()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(|| {
            find_header(headers, "Date")
                .and_then(|d| chrono::DateTime::parse_from_rfc2822(d.trim()).ok())
                .map(|dt| dt.timestamp_millis())
                .unwrap_or(0)
        });

    let label_ids = dto.label_ids.unwrap_or_default();
    let is_read = !label_ids.iter().any(|l| l.eq_ignore_ascii_case("UNREAD"));
    let is_starred = label_ids.iter().any(|l| l.eq_ignore_ascii_case("STARRED"));

    let mut plain_parts = Vec::new();
    let mut html_parts = Vec::new();
    let mut attachments = Vec::new();

    if let Some(payload) = &dto.payload {
        collect_parts(
            payload,
            body_loaded,
            &mut plain_parts,
            &mut html_parts,
            &mut attachments,
        );
    }

    let raw_html = if html_parts.is_empty() {
        None
    } else {
        Some(truncate_utf8(html_parts.join("\n"), MAX_BODY_BYTES))
    };

    let sanitized_html_body = raw_html.as_deref().map(sanitize_email_html);

    let text_body = if !plain_parts.is_empty() {
        Some(truncate_utf8(plain_parts.join("\n\n"), MAX_BODY_BYTES))
    } else if let Some(clean_html) = &sanitized_html_body {
        let rendered = html_to_plain_text(clean_html);
        if rendered.trim().is_empty() {
            None
        } else {
            Some(truncate_utf8(rendered, MAX_BODY_BYTES))
        }
    } else {
        None
    };

    let snippet = dto.snippet.unwrap_or_default();

    FetchedMessage {
        provider_message_id: dto.id,
        provider_thread_id: dto.thread_id,
        sender,
        recipients,
        subject,
        snippet,
        internal_date_ms,
        label_ids,
        is_read,
        is_starred,
        attachments,
        text_body,
        sanitized_html_body,
        body_loaded,
    }
}

fn find_header<'a>(headers: &'a [GmailHeaderDto], target: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(target))
        .map(|h| h.value.as_str())
}

fn collect_parts(
    part: &GmailMessagePartDto,
    decode_body: bool,
    plain_parts: &mut Vec<String>,
    html_parts: &mut Vec<String>,
    attachments: &mut Vec<AttachmentMetadata>,
) {
    let mime = part.mime_type.as_deref().unwrap_or("").to_ascii_lowercase();
    let filename = part
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(fname) = filename {
        if let Some(body) = &part.body {
            attachments.push(AttachmentMetadata {
                id: body
                    .attachment_id
                    .clone()
                    .or_else(|| part.part_id.clone())
                    .unwrap_or_else(|| fname.to_string()),
                filename: fname.to_string(),
                mime_type: if mime.is_empty() {
                    "application/octet-stream".to_string()
                } else {
                    mime.clone()
                },
                size_bytes: body.size.unwrap_or(0).max(0),
            });
        }
    } else if decode_body {
        if let Some(data) = part.body.as_ref().and_then(|b| b.data.as_deref()) {
            if mime == "text/plain" {
                if let Some(text) = decode_base64url_utf8(data) {
                    if !text.trim().is_empty() {
                        plain_parts.push(text);
                    }
                }
            } else if mime == "text/html" {
                if let Some(html) = decode_base64url_utf8(data) {
                    if !html.trim().is_empty() {
                        html_parts.push(html);
                    }
                }
            }
        }
    }

    if let Some(children) = &part.parts {
        for child in children {
            collect_parts(child, decode_body, plain_parts, html_parts, attachments);
        }
    }
}

pub fn decode_base64url_utf8(input: &str) -> Option<String> {
    let cleaned: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    if cleaned.is_empty() {
        return Some(String::new());
    }
    let bytes = URL_SAFE_NO_PAD.decode(cleaned.as_bytes()).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Sanitizes untrusted email HTML using `ammonia`.
/// - Strips scripts, event handlers, forms, iframes, objects, embeds, styles.
/// - Blocks all `<img>` tags so remote tracking pixels never load automatically.
/// - Restricts URL schemes to safe external schemes (`https`, `http`, `mailto`).
pub fn sanitize_email_html(raw_html: &str) -> String {
    let mut allowed_tags: HashSet<&str> = ammonia::Builder::default().clone_tags();
    for forbidden in [
        "img", "picture", "source", "svg", "math", "iframe", "frame", "object", "embed", "form",
        "input", "button", "select", "textarea", "script", "style", "link", "meta", "base",
        "video", "audio",
    ] {
        allowed_tags.remove(forbidden);
    }

    let schemes: HashSet<&str> = ["http", "https", "mailto"].into_iter().collect();

    ammonia::Builder::new()
        .tags(allowed_tags)
        .url_schemes(schemes)
        .link_rel(Some("noopener noreferrer nofollow"))
        .clean(raw_html)
        .to_string()
}

pub fn html_to_plain_text(sanitized_html: &str) -> String {
    html2text::from_read(sanitized_html.as_bytes(), 96)
}

/// Parses comma-separated RFC 5322-style email addresses while respecting quoted display names.
pub fn parse_address_list(raw: &str) -> Vec<EmailAddress> {
    if raw.trim().is_empty() {
        return Vec::new();
    }

    let mut entries = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;

    for ch in raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch == ',' && !in_quotes {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                entries.push(parse_single_address(trimmed));
            }
            current.clear();
        } else {
            current.push(ch);
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        entries.push(parse_single_address(trimmed));
    }

    entries
}

fn parse_single_address(entry: &str) -> EmailAddress {
    if let (Some(lt), Some(gt)) = (entry.rfind('<'), entry.rfind('>')) {
        if lt < gt {
            let name = entry[..lt].trim();
            let email = entry[lt + 1..gt].trim();
            let opt_name = if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            };
            return EmailAddress::new(opt_name, email);
        }
    }
    EmailAddress::new(None, entry.trim())
}

fn truncate_utf8(mut s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) && end > 0 {
        end -= 1;
    }
    s.truncate(end);
    s
}
