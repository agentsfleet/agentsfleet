//! Bounded HTTP status and allowlisted provider error code extraction for
//! `OpenAI`-compatible semantic memory calls.

use std::time::Duration;

use http::StatusCode;
use serde::Deserialize;

use crate::backend::{BackendError, known_provider_code};

#[derive(Deserialize)]
struct OpenAiErrorEnvelope {
    error: Option<OpenAiErrorBody>,
}

#[derive(Deserialize)]
struct OpenAiErrorBody {
    code: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// One OS memory page (4 KiB): `OpenAI` JSON error envelopes are ~150–400 bytes,
/// so a single 4 KiB page holds any valid provider error code while bounding
/// arbitrary HTML gateway error pages.
pub(in crate::backend::hybrid) const MAX_ERROR_BODY_BYTES: usize = 4096;

pub(super) async fn read_provider_code(
    mut response: reqwest::Response,
    timeout: Duration,
) -> Option<&'static str> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut buf = Vec::new();
    while buf.len() < MAX_ERROR_BODY_BYTES {
        let chunk = tokio::time::timeout_at(deadline, response.chunk())
            .await
            .ok()?
            .ok()?;
        let Some(chunk) = chunk else {
            break;
        };
        let remaining = MAX_ERROR_BODY_BYTES.saturating_sub(buf.len());
        let take = chunk.len().min(remaining);
        if let Some(slice) = chunk.get(..take) {
            buf.extend_from_slice(slice);
        }
    }
    extract_provider_code(&buf)
}

pub(in crate::backend::hybrid) fn extract_provider_code(body: &[u8]) -> Option<&'static str> {
    let envelope: OpenAiErrorEnvelope = serde_json::from_slice(body).ok()?;
    let err = envelope.error?;
    err.code
        .as_deref()
        .and_then(known_provider_code)
        .or_else(|| err.kind.as_deref().and_then(known_provider_code))
}

pub(in crate::backend::hybrid) const fn classify_status_with_code(
    status: StatusCode,
    provider_code: Option<&'static str>,
) -> BackendError {
    BackendError::Http {
        status: status.as_u16(),
        provider_code,
    }
}
