//! Fixed-origin requests, bounded streaming bodies, and no physical retries.

use crate::{Result, durable_task::DurableTaskRefusal, error::ErrorKind};
use af_wire::durable_task::PUBLICATION_TIME;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use afd_credential::credential::outcome::Minted;
use futures_util::StreamExt as _;
use reqwest::{Method, StatusCode};
use serde::{Serialize, de::DeserializeOwned};
use std::time::Duration;

/// How long GitHub may take over a read before it counts as unreachable. A
/// write carries a change's files, and may take the publication's own time.
const READ_TIME: Duration = Duration::from_secs(10);

pub(in crate::durable_task) struct Session<'a> {
    client: &'a reqwest::Client,
    credential: Minted,
    pub(super) installation_id: u64,
    read_only: bool,
    deadline: jiff::Timestamp,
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
    pub(super) fn resumed(client: &'a reqwest::Client, reader: Reader) -> Self {
        Self::new(client, reader.credential, reader.installation_id, true)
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
        }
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
        self.json(Method::GET, path, None::<&()>, READ_TIME).await
    }

    /// Writes `body`, which may carry a whole change.
    pub(super) async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &(impl Serialize + Sync),
    ) -> Result<T> {
        self.json(Method::POST, path, Some(body), PUBLICATION_TIME)
            .await
    }

    /// Asks one GraphQL question, which GitHub takes as a post and which
    /// changes nothing.
    pub(super) async fn query<T: DeserializeOwned>(
        &self,
        body: &(impl Serialize + Sync),
    ) -> Result<T> {
        self.json(Method::POST, "graphql", Some(body), READ_TIME)
            .await
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&(impl Serialize + Sync)>,
        patience: Duration,
    ) -> Result<T> {
        let bytes = self.bytes(method, path, body, patience).await?;
        serde_json::from_slice(&bytes)
            .map_err(af_core::json::Unreadable::from)
            .map_err(Into::into)
    }

    pub(super) async fn bytes(
        &self,
        method: Method,
        path: &str,
        body: Option<&(impl Serialize + Sync)>,
        patience: Duration,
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
        let remaining = af_core::clock::elapsed(af_core::clock::now(), self.deadline).min(patience);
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
                    .unwrap_or_else(|| af_core::clock::after(now, Duration::from_secs(300)));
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
            // One reply may hold a folder of any size, and no more of this
            // daemon's memory than one runner message does.
            if bytes.len().saturating_add(chunk.len()) > MESSAGE_BYTES_MAX {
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
