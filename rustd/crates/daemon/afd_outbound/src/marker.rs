//! Shared turn-marker formatting, HTTP status classification, bounded body
//! reads, and structured delivery logging across all five outbound posters.

use std::time::Duration;

use af_core::id::Uuid7;

use crate::delivery::Outgoing;
use crate::poster::Verdict;

/// Default per-call deadline for outbound vendor HTTP requests.
pub const DEFAULT_POST_DEADLINE: Duration = Duration::from_secs(5);

/// Default per-call deadline for `redeliver()` duplicate checks.
pub const DEFAULT_CHECK_DEADLINE: Duration = Duration::from_secs(3);

/// Maximum response body size buffered for a comment post reply (1 MiB).
pub(crate) const MAX_POST_BODY_BYTES: usize = 1024 * 1024;

/// Maximum response body size buffered for a comment-list check page (4 MiB).
pub(crate) const MAX_CHECK_PAGE_BYTES: usize = 4 * 1024 * 1024;

/// Shared structured log event emitted when any of the 5 posters delivers an answer.
pub const EVENT_OUTBOUND_DELIVERED: &str = "connector_outbound_delivered";

/// Formats the hidden HTML comment marker identifying one fleet turn.
#[must_use]
pub fn format_turn_marker(turn_id: &Uuid7) -> String {
    format!("<!-- agentsfleet:turn:{turn_id} -->")
}

/// Appends the hidden turn marker to an answer so retries can deduplicate and
/// inbound webhooks can drop self-authored echoes.
#[must_use]
pub fn append_turn_marker(answer: &str, turn_id: &Uuid7) -> String {
    format!("{answer}\n\n{}", format_turn_marker(turn_id))
}

/// Checks whether a comment body or raw response already carries `turn_id`'s marker.
#[must_use]
pub fn contains_turn_marker(text: &str, turn_id: &Uuid7) -> bool {
    text.contains(&format_turn_marker(turn_id))
}

/// Maps an HTTP status code to an outbound [`Verdict`].
///
/// 2xx delivers; 408, 429, and 5xx retry with jittered backoff; other 4xx
/// (400, 401, 403, 404, 410, 422) abandon permanently.
#[must_use]
pub const fn classify_http_status(status: u16) -> Verdict {
    match status {
        200..=299 => Verdict::Delivered,
        408 | 429 | 500..=599 => Verdict::Retryable,
        _ => Verdict::Permanent,
    }
}

/// Streams a response body up to `max_bytes`, failing retryably on transport errors or oversize bodies.
pub(crate) async fn read_bounded_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, Verdict> {
    let mut out = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_body| Verdict::Retryable)?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(Verdict::Retryable);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Streams a UTF-8 response body up to `max_bytes`.
pub(crate) async fn read_bounded_text(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<String, Verdict> {
    let bytes = read_bounded_bytes(response, max_bytes).await?;
    String::from_utf8(bytes).map_err(|_utf8| Verdict::Retryable)
}

/// Some list endpoints acknowledge an empty collection with HTTP 204.
pub(crate) async fn optional_comment_page<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
    deadline: std::time::Instant,
) -> Result<Option<T>, Verdict> {
    let remaining = deadline
        .checked_duration_since(std::time::Instant::now())
        .ok_or(Verdict::Retryable)?;
    let response = request
        .timeout(remaining)
        .send()
        .await
        .map_err(|_transport| Verdict::Retryable)?;
    let verdict = classify_http_status(response.status().as_u16());
    if verdict != Verdict::Delivered {
        return Err(verdict);
    }
    if response.status() == http::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let body = read_bounded_bytes(response, MAX_CHECK_PAGE_BYTES).await?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|_shape| Verdict::Retryable)
}

/// Emits the shared `connector_outbound_delivered` log line with zero body,
/// token, or raw tenant identifier bytes.
pub fn log_delivered(
    provider: &str,
    _workspace_id: &Uuid7,
    attempt: &'static str,
    duration_ms: u64,
) {
    let event = EVENT_OUTBOUND_DELIVERED;
    tracing::info!(provider, attempt, duration_ms, event);
}

/// Emits a structured failure log without leaking message text, tokens, or raw tenant IDs.
pub fn log_failed(
    provider: &str,
    _job: &Outgoing,
    reason: &'static str,
    verdict: Verdict,
) -> Verdict {
    let error_code = af_core::error_code::CONNECTOR_VENDOR_DEADLINE.as_str();
    let event = "connector_outbound_failed";
    tracing::warn!(error_code, provider, reason, ?verdict, event);
    verdict
}

/// Converts elapsed `Duration` to milliseconds without panicking.
#[must_use]
pub fn elapsed_ms(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
