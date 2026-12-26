//! Bounded GitHub REST JSON fetcher and rate-limit classifier for
//! [`super::LiveGithubDirectory`].

use std::time::Duration;

use af_crypto::secret::SecretString;
use afd_api_tenant::services::GithubDiscoveryError;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, RETRY_AFTER, USER_AGENT as HEADER_USER_AGENT};

pub(super) const DEFAULT_API_BASE: &str = "https://api.github.com";
const USER_AGENT: &str = "agentsfleetd";
const ACCEPT_GITHUB: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";
const HEADER_RATELIMIT_REMAINING: &str = "x-ratelimit-remaining";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

pub(super) fn api_url(
    api_base: &str,
    segments: &[&str],
) -> Result<reqwest::Url, GithubDiscoveryError> {
    let mut url = reqwest::Url::parse(api_base)
        .map_err(|_err| GithubDiscoveryError::Unavailable("invalid_api_base".to_owned()))?;
    url.path_segments_mut()
        .map_err(|()| GithubDiscoveryError::Unavailable("invalid_api_base".to_owned()))?
        .pop_if_empty()
        .extend(segments.iter().copied());
    Ok(url)
}

pub(super) async fn fetch_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: reqwest::Url,
    token: &SecretString,
    treat_404_as_none: bool,
) -> Result<Option<T>, GithubDiscoveryError> {
    let mut response = client
        .get(url)
        .bearer_auth(token.expose())
        .header(HEADER_USER_AGENT, USER_AGENT)
        .header(ACCEPT, ACCEPT_GITHUB)
        .header("x-github-api-version", GITHUB_API_VERSION)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|_err| GithubDiscoveryError::Unavailable("github_request_failed".to_owned()))?;
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN && is_rate_limited_header(response.headers()))
    {
        return Err(GithubDiscoveryError::Unavailable(
            "github_rate_limited".to_owned(),
        ));
    }
    if treat_404_as_none && status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if status == StatusCode::FORBIDDEN {
        let error_bytes = read_bounded_prefix(&mut response, MAX_ERROR_BODY_BYTES).await;
        if is_rate_limited_body(&error_bytes) {
            return Err(GithubDiscoveryError::Unavailable(
                "github_rate_limited".to_owned(),
            ));
        }
        return Err(GithubDiscoveryError::ReconnectRequired);
    }
    if status == StatusCode::UNAUTHORIZED {
        return Err(GithubDiscoveryError::ReconnectRequired);
    }
    if !status.is_success() {
        return Err(GithubDiscoveryError::Unavailable(format!(
            "github_http_{}",
            status.as_u16()
        )));
    }
    let bytes = read_bounded_body(&mut response, MAX_RESPONSE_BYTES).await?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_err| GithubDiscoveryError::Unavailable("github_response_malformed".to_owned()))
}

async fn read_bounded_body(
    response: &mut reqwest::Response,
    ceiling: usize,
) -> Result<Vec<u8>, GithubDiscoveryError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_err| {
        GithubDiscoveryError::Unavailable("github_response_read_failed".to_owned())
    })? {
        if bytes.len().saturating_add(chunk.len()) > ceiling {
            return Err(GithubDiscoveryError::Unavailable(
                "github_response_exceeded_ceiling".to_owned(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn read_bounded_prefix(response: &mut reqwest::Response, ceiling: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let remaining = ceiling.saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        if let Some(prefix) = chunk.get(..take) {
            bytes.extend_from_slice(prefix);
        }
    }
    bytes
}

fn is_rate_limited_header(headers: &reqwest::header::HeaderMap) -> bool {
    headers.contains_key(RETRY_AFTER)
        || headers
            .get(HEADER_RATELIMIT_REMAINING)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|remaining| remaining.trim() == "0")
}

fn is_rate_limited_body(body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    text.contains("rate limit")
}
