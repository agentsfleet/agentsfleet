//! Exact native presigned transfers carry neither runner tokens nor provider keys.
//! Each object is sealed and opened under the workspace's key the daemon hands over
//! with its authorization, by the cipher the daemon recorded for it
//! (`af_chunk_store`).

use crate::{Result, error};
use af_chunk_store::MAX_OBJECT_BYTES;
use af_wire::durable_task::{CheckpointObject, CheckpointTransfer};
use backon::{ExponentialBuilder, Retryable as _};
use bytes::Bytes;
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::time::Duration;

/// The longest one object may take to travel.
// limit: FS15
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// How long storage may take to accept a connection.
// limit: FS15
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum attempts for one presigned storage transfer (initial send plus two retries).
// limit: FS15
const TRANSFER_MAX_ATTEMPTS: usize = 3;
/// Initial jittered backoff between transient storage transfer retries.
// limit: FS15
const TRANSFER_INITIAL_BACKOFF: Duration = Duration::from_millis(250);
/// Maximum jittered backoff between transient storage transfer retries.
// limit: FS15
const TRANSFER_MAX_BACKOFF: Duration = Duration::from_secs(4);

#[derive(Debug, Clone)]
pub(crate) struct Transfers {
    client: reqwest::Client,
}

enum AttemptError {
    Retryable {
        error: crate::Error,
        retry_after: Option<Duration>,
    },
    Fatal(crate::Error),
}

impl AttemptError {
    const fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable { .. })
    }

    const fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Retryable { retry_after, .. } => *retry_after,
            Self::Fatal(_) => None,
        }
    }

    fn into_error(self) -> crate::Error {
        match self {
            Self::Retryable { error, .. } | Self::Fatal(error) => error,
        }
    }
}

fn is_transient_status(status: StatusCode) -> bool {
    status.is_server_error()
        || matches!(
            status,
            StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
        )
}

fn retry_builder() -> ExponentialBuilder {
    ExponentialBuilder::default()
        .with_min_delay(TRANSFER_INITIAL_BACKOFF)
        .with_max_delay(TRANSFER_MAX_BACKOFF)
        .with_max_times(TRANSFER_MAX_ATTEMPTS - 1)
        .with_jitter()
}

fn adjust_delay(
    err: &AttemptError,
    backoff: Option<Duration>,
    expires_at: Option<jiff::Timestamp>,
) -> Option<Duration> {
    let backoff = backoff?;
    let wait = err
        .retry_after()
        .map_or(backoff, |asked| asked.min(TRANSFER_MAX_BACKOFF));
    if let Some(deadline) = expires_at {
        let now = af_core::clock::now();
        if deadline <= now {
            return None;
        }
        let remaining = af_core::clock::elapsed(now, deadline);
        if remaining <= wait {
            return None;
        }
    }
    Some(wait)
}

impl Transfers {
    pub(crate) fn new() -> Result<Self> {
        #[expect(
            clippy::disallowed_methods,
            reason = "supervisor-only native presigned object URLs; no daemon or tenant credentials, no redirects or implicit client retries"
        )]
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(error::client)?;
        Ok(Self { client })
    }

    #[cfg(feature = "test-util")]
    pub(crate) const fn with_client(client: reqwest::Client) -> Self {
        Self { client }
    }

    pub(super) async fn upload(&self, transfer: &CheckpointTransfer, bytes: Vec<u8>) -> Result<()> {
        if !transfer
            .headers
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case("if-none-match") && value == "*")
        {
            return Err(error::config(
                "checkpoint upload lacks create-only authority",
            ));
        }
        if crate::byte_count(bytes.len()) > MAX_OBJECT_BYTES {
            return Err(error::config("checkpoint upload exceeds its bound"));
        }
        let (url, headers) = prepare_transfer(transfer)?;
        let payload = Bytes::from(bytes);
        let expires_at = transfer.expires_at;
        (async || {
            let timeout = remaining_timeout(expires_at).map_err(AttemptError::Fatal)?;
            let response = self
                .client
                .put(url.clone())
                .timeout(timeout)
                .headers(headers.clone())
                .body(payload.clone())
                .send()
                .await
                .map_err(|err| AttemptError::Retryable {
                    error: error::checkpoint_transfer("upload")(err),
                    retry_after: None,
                })?;
            let status = response.status();
            if status.is_success() {
                return Ok(());
            }
            // Only an accepted PUT counts: the bucket checked the body against
            // its bound checksum. Precondition/redirect/4xx refusals stop
            // immediately, while transient 408/429/5xx retry within expires_at.
            let failure = error::capture_unavailable("checkpoint upload was not accepted");
            if is_transient_status(status) {
                return Err(AttemptError::Retryable {
                    error: failure,
                    retry_after: af_providers::retry_after(response.headers()),
                });
            }
            Err(AttemptError::Fatal(failure))
        })
        .retry(retry_builder())
        .when(AttemptError::is_retryable)
        .adjust(|err, backoff| adjust_delay(err, backoff, Some(expires_at)))
        .await
        .map_err(AttemptError::into_error)
    }

    pub(super) async fn download(&self, object: &CheckpointObject) -> Result<Vec<u8>> {
        let expected = af_chunk_store::stored_length(object)?;
        let transfer = object
            .transfer
            .as_ref()
            .ok_or_else(|| error::config("checkpoint read authority is absent"))?;
        let (url, headers) = prepare_transfer(transfer)?;
        let expires_at = transfer.expires_at;
        let messages = DownloadMessages {
            body_step: "download body",
            status_mismatch: "checkpoint download does not match its descriptor",
            exceeded: "checkpoint download exceeds its descriptor",
            shorter: "checkpoint download is shorter than its descriptor",
        };
        (async || {
            let timeout = remaining_timeout(expires_at).map_err(AttemptError::Fatal)?;
            let response = self
                .client
                .get(url.clone())
                .timeout(timeout)
                .headers(headers.clone())
                .send()
                .await
                .map_err(|err| AttemptError::Retryable {
                    error: error::checkpoint_transfer("download")(err),
                    retry_after: None,
                })?;
            // `af_chunk_store::open` checks the ciphertext digest before it
            // decrypts, so the bytes are hashed once.
            read_exact_response(response, expected, messages).await
        })
        .retry(retry_builder())
        .when(AttemptError::is_retryable)
        .adjust(|err, backoff| adjust_delay(err, backoff, Some(expires_at)))
        .await
        .map_err(AttemptError::into_error)
    }

    /// Downloads one turn upload over HTTPS, enforcing the 20 MiB ceiling and exact byte length.
    pub(crate) async fn download_upload(&self, url: &str, expected_size: u64) -> Result<Vec<u8>> {
        if expected_size > af_guest_wire::uploads::MAX_UPLOAD_BYTES {
            return Err(error::config("upload exceeds the 20 MiB ceiling"));
        }
        let parsed = validate_https_url(url)?;
        let messages = DownloadMessages {
            body_step: "upload body",
            status_mismatch: "upload download did not answer 200 with expected length",
            exceeded: "upload download exceeded declared size",
            shorter: "upload download shorter than declared size",
        };
        (async || {
            let response = self
                .client
                .get(parsed.clone())
                .send()
                .await
                .map_err(|err| AttemptError::Retryable {
                    error: error::checkpoint_transfer("upload download")(err),
                    retry_after: None,
                })?;
            read_exact_response(response, expected_size, messages).await
        })
        .retry(retry_builder())
        .when(AttemptError::is_retryable)
        .adjust(|err, backoff| adjust_delay(err, backoff, None))
        .await
        .map_err(AttemptError::into_error)
    }
}

#[derive(Clone, Copy)]
struct DownloadMessages {
    body_step: &'static str,
    status_mismatch: &'static str,
    exceeded: &'static str,
    shorter: &'static str,
}

async fn read_exact_response(
    mut response: reqwest::Response,
    expected: u64,
    messages: DownloadMessages,
) -> std::result::Result<Vec<u8>, AttemptError> {
    let status = response.status();
    if is_transient_status(status) {
        return Err(AttemptError::Retryable {
            error: error::config(messages.status_mismatch),
            retry_after: af_providers::retry_after(response.headers()),
        });
    }
    if status != StatusCode::OK
        || response
            .content_length()
            .is_some_and(|length| length != expected)
    {
        return Err(AttemptError::Fatal(error::config(messages.status_mismatch)));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(expected).unwrap_or(0));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| AttemptError::Retryable {
            error: error::checkpoint_transfer(messages.body_step)(err),
            retry_after: None,
        })?
    {
        if crate::byte_count(bytes.len()) + crate::byte_count(chunk.len()) > expected {
            return Err(AttemptError::Fatal(error::config(messages.exceeded)));
        }
        bytes.extend_from_slice(&chunk);
    }
    if crate::byte_count(bytes.len()) != expected {
        return Err(AttemptError::Fatal(error::config(messages.shorter)));
    }
    Ok(bytes)
}

fn prepare_transfer(transfer: &CheckpointTransfer) -> Result<(url::Url, HeaderMap)> {
    let url = validate_https_url(&transfer.url)?;
    let _timeout = remaining_timeout(transfer.expires_at)?;
    let mut headers = HeaderMap::with_capacity(transfer.headers.len());
    for (name, value) in &transfer.headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|source| error::boundary("checkpoint signed header is invalid", source))?;
        let mut value = HeaderValue::from_str(value).map_err(|source| {
            error::boundary("checkpoint signed header value is invalid", source)
        })?;
        value.set_sensitive(true);
        headers.append(name, value);
    }
    Ok((url, headers))
}

fn remaining_timeout(expires_at: jiff::Timestamp) -> Result<Duration> {
    let now = af_core::clock::now();
    if expires_at <= now {
        return Err(error::config(
            "checkpoint transfer authority is invalid or expired",
        ));
    }
    Ok(af_core::clock::elapsed(now, expires_at).min(REQUEST_TIMEOUT))
}

#[cfg(test)]
#[path = "transfer_http/mod.rs"]
pub(crate) mod http_tests;

fn validate_https_url(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(error::config(
            "checkpoint transfer authority is invalid or expired",
        ));
    }
    Ok(url)
}
