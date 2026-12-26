//! Live GitHub App repository and branch discovery backed by the organization's
//! installation credentials and `moka` bounded TTL caches with singleflight coalescing.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_api_tenant::services::{
    GithubBranchesPage, GithubDirectory, GithubDiscoveryError, GithubRepositoriesPage,
    GithubRepository,
};
use afd_connector::{Connectors, Provider};
use afd_credential::credential::{Ask, Broker, GithubAccess, Outcome};
use afd_vault::{Kind, Vault};
use moka::future::Cache;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, RETRY_AFTER, USER_AGENT as HEADER_USER_AGENT};
use serde::Deserialize;

const DEFAULT_API_BASE: &str = "https://api.github.com";
const USER_AGENT: &str = "agentsfleetd";
const ACCEPT_GITHUB: &str = "application/vnd.github+json";
const GITHUB_API_VERSION: &str = "2022-11-28";
const HEADER_RATELIMIT_REMAINING: &str = "x-ratelimit-remaining";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_CACHE_ENTRIES: u64 = 512;
const MAX_SINGLE_REPO_ENTRIES: u64 = 4096;
const REPOS_PER_PAGE: usize = 100;
const MAX_REPO_PAGES: usize = 5;
const BRANCHES_PER_PAGE: usize = 100;

#[derive(Debug, Clone)]
struct CachedRepos {
    installation_id: u64,
    repos: Vec<GithubRepository>,
    names_lower: HashSet<String>,
}

#[derive(Debug, Clone)]
enum RepoLookup {
    Authorized(GithubRepository),
    Unauthorized,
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
    repos_cache: Cache<Uuid7, Arc<CachedRepos>>,
    single_repo_cache: Cache<(Uuid7, u64, String), RepoLookup>,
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
            repos_cache: build_cache(MAX_CACHE_ENTRIES),
            single_repo_cache: build_cache(MAX_SINGLE_REPO_ENTRIES),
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

    /// Overrides the in-memory installation cache ceiling for eviction tests.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_max_cache_entries(mut self, cap: usize) -> Self {
        self.repos_cache = build_cache(cap as u64);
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
            .map_err(|_err| GithubDiscoveryError::Unavailable("vault_read_failed".to_owned()))?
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
            .map_err(|_err| GithubDiscoveryError::Unavailable("install_check_failed".to_owned()))?;
        if !held {
            return Err(GithubDiscoveryError::NotConnected);
        }
        Ok((installation_id, handle))
    }

    async fn mint_read_only(
        &self,
        tenant: &Uuid7,
        handle: &serde_json::Value,
    ) -> Result<SecretString, GithubDiscoveryError> {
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
            Outcome::Ok(minted) => Ok(SecretString::new((*minted.token).clone())),
            Outcome::ReconnectRequired => Err(GithubDiscoveryError::ReconnectRequired),
            Outcome::Unconfigured | Outcome::UnknownIntegration => {
                Err(GithubDiscoveryError::NotConnected)
            }
            Outcome::MintFailed(_) => Err(GithubDiscoveryError::Unavailable(
                "github_token_mint_failed".to_owned(),
            )),
        }
    }

    async fn fetch_json<T: serde::de::DeserializeOwned>(
        &self,
        url: reqwest::Url,
        token: &SecretString,
        treat_404_as_none: bool,
    ) -> Result<Option<T>, GithubDiscoveryError> {
        let mut response = self
            .client
            .get(url)
            .bearer_auth(token.expose())
            .header(HEADER_USER_AGENT, USER_AGENT)
            .header(ACCEPT, ACCEPT_GITHUB)
            .header("x-github-api-version", GITHUB_API_VERSION)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(|_err| {
                GithubDiscoveryError::Unavailable("github_request_failed".to_owned())
            })?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS
            || (status == StatusCode::FORBIDDEN && is_rate_limited(response.headers()))
        {
            return Err(GithubDiscoveryError::Unavailable(
                "github_rate_limited".to_owned(),
            ));
        }
        if treat_404_as_none && status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(GithubDiscoveryError::ReconnectRequired);
        }
        if !status.is_success() {
            return Err(GithubDiscoveryError::Unavailable(format!(
                "github_http_{}",
                status.as_u16()
            )));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_err| {
            GithubDiscoveryError::Unavailable("github_response_read_failed".to_owned())
        })? {
            if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(GithubDiscoveryError::Unavailable(
                    "github_response_exceeded_ceiling".to_owned(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map(Some).map_err(|_err| {
            GithubDiscoveryError::Unavailable("github_response_malformed".to_owned())
        })
    }

    async fn load_repositories(
        &self,
        tenant: &Uuid7,
    ) -> Result<(Arc<CachedRepos>, u64, serde_json::Value), GithubDiscoveryError> {
        let (installation_id, handle) = self.read_installation(tenant).await?;
        if let Some(cached) = self.repos_cache.get(tenant).await
            && cached.installation_id == installation_id
        {
            return Ok((cached, installation_id, handle));
        }
        // Invalidate stale entry if the org reconnected a different GitHub installation.
        self.repos_cache.invalidate(tenant).await;
        let fetched = self
            .repos_cache
            .try_get_with(tenant.clone(), async {
                self.fetch_installation_repositories(tenant, installation_id, &handle)
                    .await
            })
            .await
            .map_err(|err| (*err).clone())?;
        Ok((fetched, installation_id, handle))
    }

    async fn fetch_installation_repositories(
        &self,
        tenant: &Uuid7,
        installation_id: u64,
        handle: &serde_json::Value,
    ) -> Result<Arc<CachedRepos>, GithubDiscoveryError> {
        let token = self.mint_read_only(tenant, handle).await?;
        let mut collected = Vec::new();
        for page in 1..=MAX_REPO_PAGES {
            let mut url = self.api_url(&["installation", "repositories"])?;
            url.query_pairs_mut()
                .append_pair("per_page", &REPOS_PER_PAGE.to_string())
                .append_pair("page", &page.to_string());
            let Some(payload) = self
                .fetch_json::<InstallationRepositoriesBody>(url, &token, false)
                .await?
            else {
                break;
            };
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
        let names_lower = collected
            .iter()
            .map(|r| r.full_name.to_ascii_lowercase())
            .collect();
        Ok(Arc::new(CachedRepos {
            installation_id,
            repos: collected,
            names_lower,
        }))
    }

    async fn lookup_single_repository(
        &self,
        tenant: &Uuid7,
        installation_id: u64,
        handle: &serde_json::Value,
        owner: &str,
        name: &str,
    ) -> Result<RepoLookup, GithubDiscoveryError> {
        let key = (
            tenant.clone(),
            installation_id,
            format!("{owner}/{name}").to_ascii_lowercase(),
        );
        self.single_repo_cache
            .try_get_with(key, async {
                let token = self.mint_read_only(tenant, handle).await?;
                let url = self.api_url(&["repos", owner, name])?;
                match self
                    .fetch_json::<InstallationRepoRow>(url, &token, true)
                    .await
                {
                    Ok(Some(row)) if !row.archived => {
                        Ok(RepoLookup::Authorized(GithubRepository {
                            full_name: row.full_name,
                            default_branch: row.default_branch.unwrap_or_else(|| "main".to_owned()),
                            private: row.private,
                        }))
                    }
                    Ok(Some(_) | None) => Ok(RepoLookup::Unauthorized),
                    Err(error) => Err(error),
                }
            })
            .await
            .map_err(|err| (*err).clone())
    }

    fn api_url(&self, segments: &[&str]) -> Result<reqwest::Url, GithubDiscoveryError> {
        let mut url = reqwest::Url::parse(&self.api_base)
            .map_err(|_err| GithubDiscoveryError::Unavailable("invalid_api_base".to_owned()))?;
        url.path_segments_mut()
            .map_err(|()| GithubDiscoveryError::Unavailable("invalid_api_base".to_owned()))?
            .pop_if_empty()
            .extend(segments.iter().copied());
        Ok(url)
    }
}

impl GithubDirectory for LiveGithubDirectory {
    async fn list_repositories(
        &self,
        tenant: &Uuid7,
        cursor: Option<&str>,
        query: Option<&str>,
    ) -> Result<GithubRepositoriesPage, GithubDiscoveryError> {
        let (cached, _, _) = self.load_repositories(tenant).await?;
        let needle = query.map(str::to_ascii_lowercase);
        let filtered: Vec<GithubRepository> = needle.as_deref().map_or_else(
            || cached.repos.clone(),
            |q| {
                cached
                    .repos
                    .iter()
                    .filter(|repo| repo.full_name.to_ascii_lowercase().contains(q))
                    .cloned()
                    .collect()
            },
        );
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
        Ok(GithubRepositoriesPage {
            connected: true,
            items,
            next_cursor: (next_offset < filtered.len()).then(|| next_offset.to_string()),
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
        let (cached, installation_id, handle) = self.load_repositories(tenant).await?;
        let repo = match cached
            .repos
            .iter()
            .find(|r| r.full_name.eq_ignore_ascii_case(&target))
            .cloned()
        {
            Some(found) => found,
            None => match self
                .lookup_single_repository(tenant, installation_id, &handle, owner, name)
                .await?
            {
                RepoLookup::Authorized(found) => found,
                RepoLookup::Unauthorized => {
                    return Err(GithubDiscoveryError::UnauthorizedRepository(target));
                }
            },
        };
        let token = self.mint_read_only(tenant, &handle).await?;
        let page_num = cursor
            .and_then(|raw| raw.parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .unwrap_or(1);
        let mut url = self.api_url(&["repos", owner, name, "branches"])?;
        url.query_pairs_mut()
            .append_pair("per_page", &BRANCHES_PER_PAGE.to_string())
            .append_pair("page", &page_num.to_string());
        let branches: Vec<BranchRow> = self
            .fetch_json(url, &token, false)
            .await?
            .unwrap_or_default();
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
        let (cached, installation_id, handle) = self.load_repositories(tenant).await?;
        for wanted in repositories {
            if cached.names_lower.contains(&wanted.to_ascii_lowercase()) {
                continue;
            }
            let Some((owner, name)) = wanted.split_once('/') else {
                return Err(GithubDiscoveryError::UnauthorizedRepository(wanted.clone()));
            };
            match self
                .lookup_single_repository(tenant, installation_id, &handle, owner, name)
                .await?
            {
                RepoLookup::Authorized(_) => {}
                RepoLookup::Unauthorized => {
                    return Err(GithubDiscoveryError::UnauthorizedRepository(wanted.clone()));
                }
            }
        }
        Ok(())
    }
}

fn build_cache<K, V>(cap: u64) -> Cache<K, V>
where
    K: Eq + std::hash::Hash + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    Cache::builder()
        .max_capacity(cap)
        .time_to_live(CACHE_TTL)
        .build()
}

fn is_rate_limited(headers: &reqwest::header::HeaderMap) -> bool {
    headers.contains_key(RETRY_AFTER)
        || headers
            .get(HEADER_RATELIMIT_REMAINING)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|remaining| remaining.trim() == "0")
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
