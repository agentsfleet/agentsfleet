//! Bounded GitHub REST JSON fetcher and rate-limit classifier for
//! [`super::LiveGithubDirectory`].

use std::time::Duration;

use af_crypto::secret::SecretString;
use afd_api_tenant::services::{GithubDiscoveryError, GithubRepository};
use moka::future::Cache;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, RETRY_AFTER, USER_AGENT as HEADER_USER_AGENT};
use serde::Deserialize;
use std::collections::HashSet;

pub(super) const DEFAULT_API_BASE: &str = "https://api.github.com";
pub(super) const REPOS_PER_PAGE: usize = 100;
// not a limit: moka cache freshness window; expired entries refresh from GitHub
const CACHE_TTL: Duration = Duration::from_secs(60);
const USER_AGENT: &str = "agentsfleetd";
const ACCEPT_GITHUB: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";
const HEADER_RATELIMIT_REMAINING: &str = "x-ratelimit-remaining";
// limit: DT06
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
// limit: DT06
const MAX_RESPONSE_BYTES: usize = af_wire::protocol::MESSAGE_BYTES_MAX;
// limit: CH08
const MAX_ERROR_BODY_BYTES: usize = 1024 * 1024;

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
) -> Result<T, GithubDiscoveryError> {
    let response = send_github_request(client, url, token).await?;
    decode_github_response(response).await
}

pub(super) async fn fetch_json_optional<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: reqwest::Url,
    token: &SecretString,
) -> Result<Option<T>, GithubDiscoveryError> {
    let response = send_github_request(client, url, token).await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    decode_github_response(response).await.map(Some)
}

async fn send_github_request(
    client: &reqwest::Client,
    url: reqwest::Url,
    token: &SecretString,
) -> Result<reqwest::Response, GithubDiscoveryError> {
    let response = client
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
    Ok(response)
}

async fn decode_github_response<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, GithubDiscoveryError> {
    let status = response.status();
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

#[derive(Debug, Clone)]
pub(super) struct CachedRepos {
    pub(super) repos: Vec<GithubRepository>,
    pub(super) names_lower: HashSet<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct InstallationRepositoriesBody {
    #[serde(default)]
    pub(super) total_count: Option<usize>,
    #[serde(default)]
    pub(super) repositories: Vec<InstallationRepoRow>,
}

#[derive(Debug, Deserialize)]
pub(super) struct InstallationRepoRow {
    pub(super) full_name: String,
    #[serde(default)]
    pub(super) default_branch: Option<String>,
    #[serde(default)]
    pub(super) private: bool,
    #[serde(default)]
    pub(super) archived: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct BranchRow {
    pub(super) name: String,
}

pub(super) fn repo_page_url(
    api_base: &str,
    page: usize,
) -> Result<reqwest::Url, GithubDiscoveryError> {
    let mut url = api_url(api_base, &["installation", "repositories"])?;
    url.query_pairs_mut()
        .append_pair("per_page", &REPOS_PER_PAGE.to_string())
        .append_pair("page", &page.to_string());
    Ok(url)
}

pub(super) fn push_active_repos(
    target: &mut Vec<GithubRepository>,
    rows: Vec<InstallationRepoRow>,
) {
    for repo in rows {
        if repo.archived {
            continue;
        }
        target.push(GithubRepository {
            full_name: repo.full_name,
            default_branch: repo.default_branch.unwrap_or_else(|| "main".to_owned()),
            private: repo.private,
        });
    }
}

pub(super) fn collect_page_result(
    joined: Result<
        Result<InstallationRepositoriesBody, GithubDiscoveryError>,
        tokio::task::JoinError,
    >,
    collected: &mut Vec<GithubRepository>,
) -> Result<(), GithubDiscoveryError> {
    let body = joined.map_err(|_join| {
        GithubDiscoveryError::Unavailable("github_refresh_aborted".to_owned())
    })??;
    push_active_repos(collected, body.repositories);
    Ok(())
}

pub(super) fn build_cached(mut repos: Vec<GithubRepository>) -> CachedRepos {
    repos.sort_by(|a, b| {
        a.full_name
            .to_ascii_lowercase()
            .cmp(&b.full_name.to_ascii_lowercase())
    });
    let names_lower = repos
        .iter()
        .map(|r| r.full_name.to_ascii_lowercase())
        .collect();
    CachedRepos { repos, names_lower }
}

pub(super) fn build_cache<K, V>(cap: u64) -> Cache<K, V>
where
    K: Eq + std::hash::Hash + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    Cache::builder()
        .max_capacity(cap)
        .time_to_live(CACHE_TTL)
        .build()
}
