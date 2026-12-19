//! Pushover HTTP client (`messages.json` and `users/validate.json`).

use std::time::Duration;

use af_crypto::secret::SecretString;
use af_wire::notify::NotifyPriority;
use futures_util::TryStreamExt as _;
use futures_util::future::BoxFuture;
use reqwest::{Client, Url, header};
use serde::{Deserialize, Serialize};

use super::{NotifyFailure, OutboundNotification, Vendor};
use crate::Result;
use crate::error::raise;

/// Pushover's notification send endpoint.
pub const MESSAGES_URL: &str = "https://api.pushover.net/1/messages.json";

/// Pushover's user-key validation endpoint.
pub const VALIDATE_URL: &str = "https://api.pushover.net/1/users/validate.json";

/// Maximum response bytes read from Pushover error/status replies.
const MAX_REPLY_BYTES: usize = 16 * 1024;

/// Maximum masked vendor error text kept in a refusal so the RFC 7807 `detail`
/// stays within the 200-character ceiling.
const MAX_DETAIL_BYTES: usize = 140;

/// Pushover's priority wire integers: `Low => -1`, `Normal => omitted`, `High => 1`.
#[must_use]
const fn priority_value(priority: NotifyPriority) -> Option<i8> {
    match priority {
        NotifyPriority::Low => Some(-1),
        NotifyPriority::Normal => None,
        NotifyPriority::High => Some(1),
    }
}

#[derive(Serialize)]
struct MessageBody<'a> {
    token: &'a str,
    user: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<i8>,
}

#[derive(Serialize)]
struct ValidateBody<'a> {
    token: &'a str,
    user: &'a str,
}

#[derive(Deserialize)]
struct PushoverReply {
    #[serde(default)]
    status: i32,
    #[serde(default)]
    errors: Vec<String>,
}

/// Pushover notification vendor over a pooled, guarded HTTP client.
#[derive(Debug, Clone)]
pub struct Pushover {
    client: Client,
    messages_url: Url,
    validate_url: Url,
}

impl Pushover {
    /// Builds the production Pushover client with guarded DNS and no redirects.
    ///
    /// # Errors
    /// Returns [`crate::Error`] if the HTTP client cannot be constructed.
    pub fn new() -> Result<Self> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the notify client uses the shared guarded DNS and redirect policy"
        )]
        let client = af_egress::guarded(Client::builder())
            .https_only(true)
            .connect_timeout(crate::settings::Timeouts::DEFAULT.connect())
            .retry(reqwest::retry::never())
            .build()
            .map_err(raise::client)?;
        let messages_url = Url::parse(MESSAGES_URL)?;
        let validate_url = Url::parse(VALIDATE_URL)?;
        Ok(Self {
            client,
            messages_url,
            validate_url,
        })
    }

    async fn send_inner(
        &self,
        token: &SecretString,
        user_key: &SecretString,
        notification: OutboundNotification<'_>,
        timeout: Duration,
    ) -> std::result::Result<(), NotifyFailure> {
        if token.is_empty() || user_key.is_empty() {
            return Err(NotifyFailure::InvalidCredential);
        }
        let payload = MessageBody {
            token: token.expose(),
            user: user_key.expose(),
            message: notification.message,
            title: notification.title,
            priority: priority_value(notification.priority),
        };
        let encoded = encode_json(&payload)?;
        let response = match self
            .client
            .post(self.messages_url.clone())
            .timeout(timeout)
            .header(header::CONTENT_TYPE, "application/json")
            .body(encoded)
            .send()
            .await
        {
            Ok(response) => response,
            Err(source) => {
                log_transport_fault("pushover_send_failed", source);
                return Err(NotifyFailure::DeadlineExceeded);
            }
        };
        let status = response.status().as_u16();
        let bytes = read_bounded(response).await?;
        if (200..300).contains(&status) {
            return Ok(());
        }
        if status == 429 {
            return Err(NotifyFailure::AllowanceExhausted);
        }
        if (400..500).contains(&status) {
            let detail = masked_error_detail(&bytes, token, user_key);
            return Err(NotifyFailure::VendorRefused { status, detail });
        }
        Err(NotifyFailure::DeadlineExceeded)
    }

    async fn validate_inner(
        &self,
        token: &SecretString,
        user_key: &SecretString,
        timeout: Duration,
    ) -> std::result::Result<bool, NotifyFailure> {
        if token.is_empty() || user_key.is_empty() {
            return Err(NotifyFailure::InvalidCredential);
        }
        let payload = ValidateBody {
            token: token.expose(),
            user: user_key.expose(),
        };
        let encoded = encode_json(&payload)?;
        let response = match self
            .client
            .post(self.validate_url.clone())
            .timeout(timeout)
            .header(header::CONTENT_TYPE, "application/json")
            .body(encoded)
            .send()
            .await
        {
            Ok(response) => response,
            Err(source) => {
                log_transport_fault("pushover_validate_failed", source);
                return Err(NotifyFailure::DeadlineExceeded);
            }
        };
        let status = response.status().as_u16();
        let bytes = read_bounded(response).await?;
        if (200..300).contains(&status) {
            let Ok(parsed) = serde_json::from_slice::<PushoverReply>(&bytes) else {
                return Err(NotifyFailure::DeadlineExceeded);
            };
            return Ok(parsed.status == 1);
        }
        if status == 429 {
            return Err(NotifyFailure::AllowanceExhausted);
        }
        if (400..500).contains(&status) {
            return Ok(false);
        }
        Err(NotifyFailure::DeadlineExceeded)
    }
}

impl Vendor for Pushover {
    fn send<'a>(
        &'a self,
        token: &'a SecretString,
        user_key: &'a SecretString,
        notification: OutboundNotification<'a>,
        timeout: Duration,
    ) -> BoxFuture<'a, std::result::Result<(), NotifyFailure>> {
        Box::pin(self.send_inner(token, user_key, notification, timeout))
    }

    fn validate_user<'a>(
        &'a self,
        token: &'a SecretString,
        user_key: &'a SecretString,
        timeout: Duration,
    ) -> BoxFuture<'a, std::result::Result<bool, NotifyFailure>> {
        Box::pin(self.validate_inner(token, user_key, timeout))
    }
}

fn encode_json<T: Serialize>(payload: &T) -> std::result::Result<String, NotifyFailure> {
    serde_json::to_string(payload).map_err(|_err| NotifyFailure::DeadlineExceeded)
}

async fn read_bounded(response: reqwest::Response) -> std::result::Result<Vec<u8>, NotifyFailure> {
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    loop {
        match stream.try_next().await {
            Ok(Some(chunk)) => {
                let room = MAX_REPLY_BYTES.saturating_sub(bytes.len());
                bytes.extend(chunk.iter().copied().take(room));
                if bytes.len() >= MAX_REPLY_BYTES {
                    break;
                }
            }
            Ok(None) => break,
            Err(_source) => return Err(NotifyFailure::DeadlineExceeded),
        }
    }
    Ok(bytes)
}

fn log_transport_fault(event: &'static str, source: reqwest::Error) {
    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
    let blocked = af_egress::blocked_address(&source);
    let timed_out = source.is_timeout();
    let reason = source.without_url().to_string();
    tracing::warn!(event, error_code, blocked, timed_out, reason);
}

fn masked_error_detail(bytes: &[u8], token: &SecretString, user_key: &SecretString) -> String {
    let raw = serde_json::from_slice::<PushoverReply>(bytes)
        .ok()
        .filter(|reply| !reply.errors.is_empty())
        .map_or_else(
            || String::from_utf8_lossy(bytes).trim().to_owned(),
            |reply| reply.errors.join("; "),
        );
    let mut secrets: [&str; 2] = [token.expose(), user_key.expose()];
    if secrets[1].len() > secrets[0].len() {
        secrets.swap(0, 1);
    }
    let mut scrubbed = String::with_capacity(raw.len());
    let mut idx = 0;
    while idx < raw.len() {
        let rest = &raw[idx..];
        if let Some(matched) = secrets
            .iter()
            .copied()
            .find(|s| !s.is_empty() && rest.starts_with(s))
        {
            scrubbed.push_str("[masked]");
            idx += matched.len();
        } else if let Some(ch) = rest.chars().next() {
            scrubbed.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    let trimmed = scrubbed.trim();
    if trimmed.is_empty() {
        return "request refused by Pushover".to_owned();
    }
    let cut = trimmed.floor_char_boundary(MAX_DETAIL_BYTES.min(trimmed.len()));
    trimmed.get(..cut).unwrap_or_default().to_owned()
}

#[cfg(test)]
#[path = "pushover_tests.rs"]
mod tests;
