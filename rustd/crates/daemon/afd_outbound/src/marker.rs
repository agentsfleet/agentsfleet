//! Shared turn-marker formatting, HTTP status classification, and structured
//! delivery logging across all five outbound posters (`M269_002` §2).

use std::time::Duration;

use af_core::id::Uuid7;

use crate::delivery::Outgoing;
use crate::poster::Verdict;

/// Default per-call deadline for outbound vendor HTTP requests.
// limit: CN04
pub const DEFAULT_POST_DEADLINE: Duration = Duration::from_secs(5);

/// Default per-call deadline for `redeliver()` duplicate checks.
// limit: CN05
pub const DEFAULT_CHECK_DEADLINE: Duration = Duration::from_secs(3);

/// Shared structured log event emitted when any of the 5 posters delivers an answer.
pub const EVENT_OUTBOUND_DELIVERED: &str = "app_outbound_delivered";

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

/// Parses a numeric `Retry-After` delta-seconds header (RFC 9110 §10.2.3).
#[must_use]
pub(crate) fn parse_retry_after(headers: &http::HeaderMap) -> Option<Duration> {
    headers
        .get(http::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

/// Attaches a vendor `Retry-After` hint to a retryable verdict.
#[must_use]
pub(crate) const fn with_retry_after(verdict: Verdict, retry_after: Option<Duration>) -> Verdict {
    match (verdict, retry_after) {
        (Verdict::Retryable, Some(wait)) => Verdict::RetryAfter(wait),
        (other, _) => other,
    }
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
    let retry_after = parse_retry_after(response.headers());
    let verdict = with_retry_after(
        classify_http_status(response.status().as_u16()),
        retry_after,
    );
    if verdict != Verdict::Delivered {
        return Err(verdict);
    }
    if response.status() == http::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let body = response.bytes().await.map_err(|_body| Verdict::Retryable)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|_shape| Verdict::Retryable)
}

/// Emits the shared `app_outbound_delivered` log line with zero body or
/// token bytes.
pub fn log_delivered(
    provider: &str,
    workspace_id: &Uuid7,
    attempt: &'static str,
    duration_ms: u64,
) {
    let workspace_id = workspace_id.as_str();
    let event = EVENT_OUTBOUND_DELIVERED;
    tracing::info!(provider, workspace_id, attempt, duration_ms, event);
}

/// Emits a structured failure log without leaking message text or tokens.
pub fn log_failed(
    provider: &str,
    job: &Outgoing,
    reason: &'static str,
    verdict: Verdict,
) -> Verdict {
    let workspace_id = job.workspace_id.as_str();
    let fleet_id = job.fleet_id.as_str();
    let event = "app_outbound_failed";
    tracing::warn!(provider, workspace_id, fleet_id, reason, ?verdict, event);
    verdict
}

/// Converts elapsed `Duration` to milliseconds without panicking.
#[must_use]
pub fn elapsed_ms(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_retry_after_reads_delta_seconds_and_ignores_invalid() {
        let mut headers = http::HeaderMap::new();
        assert_eq!(parse_retry_after(&headers), None);

        headers.insert(
            http::header::RETRY_AFTER,
            http::HeaderValue::from_static(" 45 "),
        );
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(45)));

        headers.insert(
            http::header::RETRY_AFTER,
            http::HeaderValue::from_static("not-a-number"),
        );
        assert_eq!(parse_retry_after(&headers), None);
    }
}
