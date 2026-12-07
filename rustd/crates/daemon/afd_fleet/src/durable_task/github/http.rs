//! Fixed-origin requests, bounded streaming bodies, and no physical retries.

use crate::{Result, durable_task::DurableTaskRefusal, error::ErrorKind};
use afd_credential::credential::outcome::Minted;
use futures_util::StreamExt as _;
use reqwest::{Method, StatusCode};
use serde::{Serialize, de::DeserializeOwned};

/// Timeout, cooldown, and response size bounds for durable-task GitHub API calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GithubHttpLimits {
    /// Per-request timeout for GitHub REST calls.
    pub api_timeout: std::time::Duration,
    /// Fallback cooldown when GitHub returns 429/403 rate-limit without reset headers.
    pub rate_limit_fallback_cooldown: std::time::Duration,
    /// Maximum GitHub REST response body bytes streamed into memory.
    pub max_response_bytes: usize,
}

impl Default for GithubHttpLimits {
    fn default() -> Self {
        Self {
            api_timeout: std::time::Duration::from_secs(10),
            rate_limit_fallback_cooldown: std::time::Duration::from_secs(300),
            max_response_bytes: 2 * 1024 * 1024,
        }
    }
}

pub(in crate::durable_task) struct Session<'a> {
    client: &'a reqwest::Client,
    credential: Minted,
    pub(super) installation_id: u64,
    read_only: bool,
    deadline: jiff::Timestamp,
    limits: GithubHttpLimits,
}

/// A read session's credential, kept past the report that minted it so the
/// daemon can read its head once more after the report arms a wait. It is a
/// reader's installation token and expires when that token does.
#[derive(Debug, Clone)]
pub(in crate::durable_task) struct Reader {
    credential: Minted,
    installation_id: u64,
}

impl<'a> Session<'a> {
    /// The credential this read session holds, for one later read.
    pub(in crate::durable_task) fn reader(&self) -> Option<Reader> {
        self.read_only.then(|| Reader {
            credential: self.credential.clone(),
            installation_id: self.installation_id,
        })
    }

    /// A read session over `client` again, from a kept credential.
    pub(super) fn resumed(
        client: &'a reqwest::Client,
        reader: Reader,
        limits: GithubHttpLimits,
    ) -> Self {
        Self::new(client, reader.credential, reader.installation_id, true).with_limits(limits)
    }

    pub(super) const fn new(
        client: &'a reqwest::Client,
        credential: Minted,
        installation_id: u64,
        read_only: bool,
    ) -> Self {
        let deadline = credential.expires_at;
        Self {
            client,
            credential,
            installation_id,
            read_only,
            deadline,
            limits: GithubHttpLimits {
                api_timeout: std::time::Duration::from_secs(10),
                rate_limit_fallback_cooldown: std::time::Duration::from_secs(300),
                max_response_bytes: 2 * 1024 * 1024,
            },
        }
    }

    pub(super) const fn with_limits(mut self, limits: GithubHttpLimits) -> Self {
        self.limits = limits;
        self
    }

    pub(in crate::durable_task) fn with_deadline(mut self, deadline: jiff::Timestamp) -> Self {
        self.deadline = self.deadline.min(deadline);
        self
    }

    pub(super) fn read_credential(&self) -> Result<&Minted> {
        if !self.read_only {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        Ok(&self.credential)
    }

    pub(super) async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.json(Method::GET, path, None::<&()>).await
    }

    pub(super) async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &(impl Serialize + Sync),
    ) -> Result<T> {
        self.json(Method::POST, path, Some(body)).await
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&(impl Serialize + Sync)>,
    ) -> Result<T> {
        let bytes = self.bytes(method, path, body).await?;
        serde_json::from_slice(&bytes)
            .map_err(af_core::json::Unreadable::from)
            .map_err(Into::into)
    }

    pub(super) async fn bytes(
        &self,
        method: Method,
        path: &str,
        body: Option<&(impl Serialize + Sync)>,
    ) -> Result<Vec<u8>> {
        let mut url = reqwest::Url::parse("https://api.github.com/")
            .map_err(|_invalid| DurableTaskRefusal::InvalidTarget)?;
        // No caller-supplied authority or query can redirect a credential.
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(path, query)| (path, Some(query)));
        url.set_path(path);
        url.set_query(query);
        let mut request = self
            .client
            .request(method, url)
            .bearer_auth(self.credential.token.as_str())
            .header("user-agent", "agentsfleet")
            .header("x-github-api-version", "2022-11-28")
            .header("accept", "application/vnd.github+json");
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(serde_json::to_vec(body).map_err(af_core::json::Unreadable::from)?);
        }
        let remaining = af_core::clock::elapsed(af_core::clock::now(), self.deadline)
            .min(self.limits.api_timeout);
        if remaining.is_zero() {
            return Err(DurableTaskRefusal::StaleState.into());
        }
        let response = request.timeout(remaining).send().await?;
        let status = response.status();
        if status != StatusCode::OK && status != StatusCode::CREATED {
            if status == StatusCode::TOO_MANY_REQUESTS
                || status == StatusCode::FORBIDDEN
                    && response
                        .headers()
                        .get("x-ratelimit-remaining")
                        .is_some_and(|value| value == "0")
            {
                let headers = response.headers();
                let now = af_core::clock::now();
                let retry = headers
                    .get("retry-after")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .and_then(|seconds| {
                        now.checked_add(jiff::SignedDuration::from_secs(
                            i64::try_from(seconds).ok()?,
                        ))
                        .ok()
                    });
                let reset = headers
                    .get("x-ratelimit-reset")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse().ok())
                    .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok());
                let until = retry
                    .into_iter()
                    .chain(reset)
                    .max()
                    .filter(|until| *until > now)
                    .unwrap_or_else(|| {
                        af_core::clock::after(now, self.limits.rate_limit_fallback_cooldown)
                    });
                return Err(ErrorKind::DurableTaskRemoteCooldown {
                    status: status.as_u16(),
                    until,
                }
                .into());
            }
            return Err(ErrorKind::DurableTaskRemoteStatus {
                status: status.as_u16(),
            }
            .into());
        }
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if bytes.len().saturating_add(chunk.len()) > self.limits.max_response_bytes {
                return Err(DurableTaskRefusal::InvalidTarget.into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

pub(super) fn path(parts: &[&str]) -> Result<String> {
    let mut url = reqwest::Url::parse("https://api.github.com/")
        .map_err(|_invalid| DurableTaskRefusal::InvalidTarget)?;
    url.path_segments_mut()
        .map_err(|_invalid| DurableTaskRefusal::InvalidTarget)?
        .extend(parts);
    Ok(url.path().to_owned())
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
