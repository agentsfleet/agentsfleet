//! Live GitHub App repository and branch discovery backed by the organization's
//! installation credentials and a bounded short-lived in-memory cache.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use afd_api_tenant::services::{
    GithubBranchesPage, GithubDirectory, GithubDiscoveryError, GithubRepositoriesPage,
    GithubRepository,
};
use afd_connector::{Connectors, Provider};
use afd_credential::credential::{Ask, Broker, GithubAccess, Outcome};
use afd_vault::{Kind, Vault};
use reqwest::header::{ACCEPT, USER_AGENT as HEADER_USER_AGENT};
use serde::Deserialize;
use tokio::sync::RwLock;

const DEFAULT_API_BASE: &str = "https://api.github.com";
const USER_AGENT: &str = "agentsfleetd";
const ACCEPT_GITHUB: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_CACHE_ENTRIES: usize = 512;
const REPOS_PER_PAGE: usize = 100;
const MAX_REPO_PAGES: usize = 5;
const BRANCHES_PER_PAGE: usize = 100;

#[derive(Debug, Clone)]
struct CachedRepos {
    installation_id: u64,
    fetched_at: Instant,
    repos: Vec<GithubRepository>,
}

/// Production [`GithubDirectory`] calling GitHub's installation APIs with
/// short-lived read-only installation tokens minted by [`Broker`].
#[derive(Debug, Clone)]
pub struct LiveGithubDirectory {
    vault: Vault,
    connectors: Connectors,
    broker: Arc<Broker>,
    client: reqwest::Client,
    api_base: String,
    max_cache_entries: usize,
    cache: Arc<RwLock<BTreeMap<Uuid7, CachedRepos>>>,
}

impl LiveGithubDirectory {
    /// Creates a GitHub discovery directory over the shared vault, connector
    /// store, credential broker, and HTTP client.
    #[must_use]
    pub fn new(
        vault: Vault,
        connectors: Connectors,
        broker: Arc<Broker>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            vault,
            connectors,
            broker,
            client,
            api_base: DEFAULT_API_BASE.to_owned(),
            max_cache_entries: MAX_CACHE_ENTRIES,
            cache: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    /// Points GitHub API calls at a local test origin.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        let base = api_base.into();
        base.trim_end_matches('/').clone_into(&mut self.api_base);
        self
    }

    /// Overrides the in-memory cache ceiling for eviction tests.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub const fn with_max_cache_entries(mut self, cap: usize) -> Self {
        self.max_cache_entries = cap;
        self
    }

    async fn read_installation(
        &self,
        tenant: &Uuid7,
    ) -> Result<(u64, serde_json::Value), GithubDiscoveryError> {
        let opened = self
            .vault
            .tenant_load_with_kind(tenant, "github")
            .await
            .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))?
            .filter(|entry| entry.kind == Kind::Connection)
            .ok_or(GithubDiscoveryError::NotConnected)?;
        let handle: serde_json::Value = serde_json::from_slice(opened.bytes.expose())
            .map_err(|_malformed| GithubDiscoveryError::ReconnectRequired)?;
        let installation_id = afd_credential::credential::github::installation(&handle)
            .ok_or(GithubDiscoveryError::ReconnectRequired)?;
        let held = self
            .connectors
            .install_held(tenant, Provider::GitHub, &installation_id.to_string())
            .await
            .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))?;
        if !held {
            return Err(GithubDiscoveryError::NotConnected);
        }
        Ok((installation_id, handle))
    }

    async fn mint_read_only(
        &self,
        tenant: &Uuid7,
        handle: &serde_json::Value,
    ) -> Result<String, GithubDiscoveryError> {
        match self
            .broker
            .mint(Ask {
                tenant_id: tenant,
                handle,
                github_access: GithubAccess::ReadOnly,
                now: af_core::clock::now(),
            })
            .await
        {
            Outcome::Ok(minted) => Ok((*minted.token).clone()),
            Outcome::ReconnectRequired => Err(GithubDiscoveryError::ReconnectRequired),
            Outcome::Unconfigured | Outcome::UnknownIntegration => {
                Err(GithubDiscoveryError::NotConnected)
            }
            Outcome::MintFailed(_) => Err(GithubDiscoveryError::Unavailable(
                "github token mint failed".to_owned(),
            )),
        }
    }

    async fn fetch_json<T: serde::de::DeserializeOwned>(
        &self,
        url: reqwest::Url,
        token: &str,
    ) -> Result<T, GithubDiscoveryError> {
        let mut response = self
            .client
            .get(url)
            .bearer_auth(token)
            .header(HEADER_USER_AGENT, USER_AGENT)
            .header(ACCEPT, ACCEPT_GITHUB)
            .header("x-github-api-version", GITHUB_API_VERSION)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(GithubDiscoveryError::ReconnectRequired);
        }
        if !status.is_success() {
            return Err(GithubDiscoveryError::Unavailable(format!(
                "github answered HTTP {}",
                status.as_u16()
            )));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(GithubDiscoveryError::Unavailable(
                    "github response exceeded size ceiling".to_owned(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes)
            .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))
    }

    async fn load_repositories(
        &self,
        tenant: &Uuid7,
        bypass_cache: bool,
    ) -> Result<(Vec<GithubRepository>, bool), GithubDiscoveryError> {
        let (installation_id, handle) = self.read_installation(tenant).await?;
        if !bypass_cache {
            let guard = self.cache.read().await;
            if let Some(cached) = guard.get(tenant)
                && cached.installation_id == installation_id
                && cached.fetched_at.elapsed() < CACHE_TTL
            {
                return Ok((cached.repos.clone(), true));
            }
        }
        let token = self.mint_read_only(tenant, &handle).await?;
        let mut collected = Vec::new();
        for page in 1..=MAX_REPO_PAGES {
            let mut url = reqwest::Url::parse(&self.api_base)
                .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))?;
            url.path_segments_mut()
                .map_err(|()| GithubDiscoveryError::Unavailable("invalid api base".to_owned()))?
                .pop_if_empty()
                .extend(["installation", "repositories"]);
            url.query_pairs_mut()
                .append_pair("per_page", &REPOS_PER_PAGE.to_string())
                .append_pair("page", &page.to_string());
            let payload: InstallationRepositoriesBody = self.fetch_json(url, &token).await?;
            let page_len = payload.repositories.len();
            for repo in payload.repositories {
                if repo.archived {
                    continue;
                }
                collected.push(GithubRepository {
                    full_name: repo.full_name,
                    default_branch: repo.default_branch.unwrap_or_else(|| "main".to_owned()),
                    private: repo.private,
                });
            }
            if page_len < REPOS_PER_PAGE {
                break;
            }
        }
        collected.sort_by(|a, b| {
            a.full_name
                .to_ascii_lowercase()
                .cmp(&b.full_name.to_ascii_lowercase())
        });
        {
            let mut guard = self.cache.write().await;
            if guard.len() >= self.max_cache_entries {
                guard.retain(|_, entry| entry.fetched_at.elapsed() < CACHE_TTL);
                if guard.len() >= self.max_cache_entries
                    && let Some(oldest_key) = guard.keys().next().cloned()
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(
                tenant.clone(),
                CachedRepos {
                    installation_id,
                    fetched_at: Instant::now(),
                    repos: collected.clone(),
                },
            )
        };
        Ok((collected, false))
    }
}

impl GithubDirectory for LiveGithubDirectory {
    async fn list_repositories(
        &self,
        tenant: &Uuid7,
        cursor: Option<&str>,
        query: Option<&str>,
    ) -> Result<GithubRepositoriesPage, GithubDiscoveryError> {
        let (repos, _from_cache) = self.load_repositories(tenant, false).await?;
        let needle = query.map(str::to_ascii_lowercase);
        let filtered: Vec<GithubRepository> = match needle.as_deref() {
            Some(q) => repos
                .into_iter()
                .filter(|repo| repo.full_name.to_ascii_lowercase().contains(q))
                .collect(),
            None => repos,
        };
        let offset = cursor
            .and_then(|raw| raw.parse::<usize>().ok())
            .unwrap_or(0);
        let items: Vec<GithubRepository> = filtered
            .iter()
            .skip(offset)
            .take(REPOS_PER_PAGE)
            .cloned()
            .collect();
        let next_offset = offset.saturating_add(items.len());
        let next_cursor = (next_offset < filtered.len()).then(|| next_offset.to_string());
        Ok(GithubRepositoriesPage {
            connected: true,
            items,
            next_cursor,
        })
    }

    async fn list_branches(
        &self,
        tenant: &Uuid7,
        owner: &str,
        name: &str,
        cursor: Option<&str>,
    ) -> Result<GithubBranchesPage, GithubDiscoveryError> {
        let target = format!("{owner}/{name}");
        let (repos, from_cache) = self.load_repositories(tenant, false).await?;
        let matched = repos
            .iter()
            .find(|repo| repo.full_name.eq_ignore_ascii_case(&target))
            .cloned();
        let repo = match matched {
            Some(found) => found,
            None if from_cache => {
                let (fresh, _) = self.load_repositories(tenant, true).await?;
                fresh
                    .into_iter()
                    .find(|repo| repo.full_name.eq_ignore_ascii_case(&target))
                    .ok_or_else(|| GithubDiscoveryError::UnauthorizedRepository(target.clone()))?
            }
            None => return Err(GithubDiscoveryError::UnauthorizedRepository(target)),
        };

        let (_installation_id, handle) = self.read_installation(tenant).await?;
        let token = self.mint_read_only(tenant, &handle).await?;
        let page_num = cursor
            .and_then(|raw| raw.parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .unwrap_or(1);
        let mut url = reqwest::Url::parse(&self.api_base)
            .map_err(|err| GithubDiscoveryError::Unavailable(err.to_string()))?;
        url.path_segments_mut()
            .map_err(|()| GithubDiscoveryError::Unavailable("invalid api base".to_owned()))?
            .pop_if_empty()
            .extend(["repos", owner, name, "branches"]);
        url.query_pairs_mut()
            .append_pair("per_page", &BRANCHES_PER_PAGE.to_string())
            .append_pair("page", &page_num.to_string());
        let branches: Vec<BranchRow> = self.fetch_json(url, &token).await?;
        let has_more = branches.len() >= BRANCHES_PER_PAGE;
        let mut names: Vec<String> = branches.into_iter().map(|b| b.name).collect();
        if page_num == 1
            && let Some(pos) = names
                .iter()
                .position(|branch| branch == &repo.default_branch)
        {
            let default = names.remove(pos);
            names.insert(0, default);
        }
        Ok(GithubBranchesPage {
            default_branch: Some(repo.default_branch),
            items: names,
            next_cursor: has_more.then(|| page_num.saturating_add(1).to_string()),
        })
    }

    async fn verify_repositories(
        &self,
        tenant: &Uuid7,
        repositories: &[String],
    ) -> Result<(), GithubDiscoveryError> {
        if repositories.is_empty() {
            return Ok(());
        }
        let (repos, from_cache) = self.load_repositories(tenant, false).await?;
        let missing = find_unauthorized(&repos, repositories);
        match missing {
            None => Ok(()),
            Some(repo) if !from_cache => Err(GithubDiscoveryError::UnauthorizedRepository(repo)),
            Some(_) => {
                let (fresh, _) = self.load_repositories(tenant, true).await?;
                find_unauthorized(&fresh, repositories).map_or(Ok(()), |repo| {
                    Err(GithubDiscoveryError::UnauthorizedRepository(repo))
                })
            }
        }
    }
}

fn find_unauthorized(authorized: &[GithubRepository], requested: &[String]) -> Option<String> {
    requested
        .iter()
        .find(|wanted| {
            !authorized
                .iter()
                .any(|repo| repo.full_name.eq_ignore_ascii_case(wanted))
        })
        .cloned()
}

#[derive(Debug, Deserialize)]
struct InstallationRepositoriesBody {
    #[serde(default)]
    repositories: Vec<InstallationRepoRow>,
}

#[derive(Debug, Deserialize)]
struct InstallationRepoRow {
    full_name: String,
    #[serde(default)]
    default_branch: Option<String>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    archived: bool,
}

#[derive(Debug, Deserialize)]
struct BranchRow {
    name: String,
}

#[cfg(all(test, feature = "test-util"))]
#[path = "integration_github.rs"]
mod integration_github;
