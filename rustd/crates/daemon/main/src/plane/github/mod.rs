//! Live GitHub App repository and branch discovery backed by the organization's
//! installation credentials and a bounded `moka` TTL cache with singleflight coalescing.

mod http;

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
use serde::Deserialize;

use self::http::{DEFAULT_API_BASE, api_url, fetch_json};

const CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_CACHE_ENTRIES: u64 = 512;
const REPOS_PER_PAGE: usize = 100;
/// Bounded at 50 pages (5,000 repositories) per installation refresh to protect
/// GitHub API installation rate limits while avoiding 500-repo truncation.
const MAX_REPO_PAGES: usize = 50;
const BRANCHES_PER_PAGE: usize = 100;

#[derive(Debug, Clone)]
struct CachedRepos {
    repos: Vec<GithubRepository>,
    names_lower: HashSet<String>,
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
    repos_cache: Cache<(Uuid7, u64), Arc<CachedRepos>>,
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

    async fn load_repositories(
        &self,
        tenant: &Uuid7,
    ) -> Result<(Arc<CachedRepos>, u64, serde_json::Value), GithubDiscoveryError> {
        let (installation_id, handle) = self.read_installation(tenant).await?;
        let key = (tenant.clone(), installation_id);
        let fetched = self
            .repos_cache
            .try_get_with(key, async {
                self.fetch_installation_repositories(tenant, &handle).await
            })
            .await
            .map_err(|err| (*err).clone())?;
        Ok((fetched, installation_id, handle))
    }

    async fn fetch_installation_repositories(
        &self,
        tenant: &Uuid7,
        handle: &serde_json::Value,
    ) -> Result<Arc<CachedRepos>, GithubDiscoveryError> {
        let token = self.mint_read_only(tenant, handle).await?;
        let mut collected = Vec::new();
        for page in 1..=MAX_REPO_PAGES {
            let mut url = api_url(&self.api_base, &["installation", "repositories"])?;
            url.query_pairs_mut()
                .append_pair("per_page", &REPOS_PER_PAGE.to_string())
                .append_pair("page", &page.to_string());
            let Some(payload) =
                fetch_json::<InstallationRepositoriesBody>(&self.client, url, &token, false)
                    .await?
            else {
                break;
            };
            let page_len = payload.repositories.len();
            let total_count = payload.total_count;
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
            let reached_total =
                total_count.is_some_and(|total| page.saturating_mul(REPOS_PER_PAGE) >= total);
            if page_len < REPOS_PER_PAGE || reached_total {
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
            repos: collected,
            names_lower,
        }))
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
        let Some(repo) = cached
            .repos
            .iter()
            .find(|r| r.full_name.eq_ignore_ascii_case(&target))
            .cloned()
        else {
            return Err(GithubDiscoveryError::UnauthorizedRepository(target));
        };
        let token = self.mint_read_only(tenant, &handle).await?;
        let page_num = cursor
            .and_then(|raw| raw.parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .unwrap_or(1);
        let mut url = api_url(&self.api_base, &["repos", owner, name, "branches"])?;
        url.query_pairs_mut()
            .append_pair("per_page", &BRANCHES_PER_PAGE.to_string())
            .append_pair("page", &page_num.to_string());
        let Some(branches) = fetch_json::<Vec<BranchRow>>(&self.client, url, &token, true).await?
        else {
            self.repos_cache
                .invalidate(&(tenant.clone(), installation_id))
                .await;
            return Err(GithubDiscoveryError::UnauthorizedRepository(target));
        };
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
        let (cached, _, _) = self.load_repositories(tenant).await?;
        for wanted in repositories {
            if !cached.names_lower.contains(&wanted.to_ascii_lowercase()) {
                return Err(GithubDiscoveryError::UnauthorizedRepository(wanted.clone()));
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

#[derive(Debug, Deserialize)]
struct InstallationRepositoriesBody {
    #[serde(default)]
    total_count: Option<usize>,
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
mod integration_github;
