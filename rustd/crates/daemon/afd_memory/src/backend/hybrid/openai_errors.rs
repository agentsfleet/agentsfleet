//! Bounded HTTP transport, jittered inline retry, and allowlisted provider
//! error code extraction for `OpenAI`-compatible semantic memory calls.

use std::sync::Arc;
use std::time::Duration;

use af_crypto::secret::SecretString;
use backon::{ExponentialBuilder, Retryable as _};
use http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::backend::{BackendError, known_provider_code};

/// Single jittered inline retry absorbs brief upstream 5xx / 429 / connection
/// resets inside the one deadline the caller gave the whole call.
// limit: ME01
const INLINE_RETRY_MAX_TIMES: usize = 1;
// limit: ME01
const INLINE_RETRY_MIN_DELAY: Duration = Duration::from_millis(100);
// limit: ME01
const INLINE_RETRY_MAX_DELAY: Duration = Duration::from_millis(250);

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

/// 1 MiB ceiling (matching `CH08` and `AU05`): holds full provider and
/// OpenAI-compatible gateway/proxy JSON error envelopes so `insufficient_quota`
/// and `invalid_api_key` classify reliably without truncating mid-JSON.
// limit: ME04
pub(in crate::backend::hybrid) const MAX_ERROR_BODY_BYTES: usize = 1024 * 1024;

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

pub(super) async fn post_json<Req, Resp>(
    client: &reqwest::Client,
    api_key: &SecretString,
    url: &str,
    body: &Req,
    timeout: Duration,
) -> Result<Resp, BackendError>
where
    Req: Serialize + Sync + ?Sized,
    Resp: for<'de> Deserialize<'de>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    let policy = ExponentialBuilder::default()
        .with_min_delay(INLINE_RETRY_MIN_DELAY)
        .with_max_delay(INLINE_RETRY_MAX_DELAY)
        .with_max_times(INLINE_RETRY_MAX_TIMES)
        .with_jitter();
    (|| post_json_once(client, api_key, url, body, deadline))
        .retry(policy)
        .when(|err| {
            err.is_retryable()
                && err.hold().is_none()
                && !matches!(err, BackendError::Timeout)
                && deadline.saturating_duration_since(tokio::time::Instant::now())
                    > INLINE_RETRY_MAX_DELAY
        })
        .await
}

async fn post_json_once<Req, Resp>(
    client: &reqwest::Client,
    api_key: &SecretString,
    url: &str,
    body: &Req,
    deadline: tokio::time::Instant,
) -> Result<Resp, BackendError>
where
    Req: Serialize + Sync + ?Sized,
    Resp: for<'de> Deserialize<'de>,
{
    let request = client
        .post(url)
        .bearer_auth(api_key.expose())
        .json(body)
        .send();
    let response = tokio::time::timeout_at(deadline, request)
        .await
        .map_err(|_elapsed| BackendError::Timeout)?
        .map_err(|err| BackendError::Transport(Arc::new(err)))?;
    let status = response.status();
    if !status.is_success() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let provider_code = read_provider_code(response, remaining).await;
        return Err(classify_status_with_code(status, provider_code));
    }
    let bytes = tokio::time::timeout_at(deadline, response.bytes())
        .await
        .map_err(|_elapsed| BackendError::Timeout)?
        .map_err(|err| BackendError::Transport(Arc::new(err)))?;
    serde_json::from_slice(&bytes).map_err(|err| BackendError::Decode(Arc::new(err)))
}
