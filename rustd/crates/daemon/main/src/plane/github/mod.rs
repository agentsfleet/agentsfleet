//! Live GitHub App repository and branch discovery backed by the organization's
//! installation credentials and a bounded `moka` TTL cache with singleflight coalescing.

mod http;

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_api_tenant::services::{
    GithubBranchesPage, GithubDirectory, GithubDiscoveryError, GithubRepositoriesPage,
    GithubRepository,
};
use afd_app::{Apps, Provider};
use afd_credential::credential::{Ask, Broker, GithubAccess, Outcome};
use afd_vault::{Kind, Vault};
use moka::future::Cache;
use tokio::task::JoinSet;

use self::http::{
    BranchRow, CachedRepos, DEFAULT_API_BASE, InstallationRepositoriesBody, REPOS_PER_PAGE,
    api_url, build_cache, build_cached, collect_page_result, fetch_json, fetch_json_optional,
    push_active_repos, repo_page_url,
};

// limit: DT06
const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);
// not a limit: in-memory moka cache eviction bound; evicted entries re-fetch from GitHub
const MAX_CACHE_ENTRIES: u64 = 512;
// not a limit: concurrency pace for parallel GitHub page fetches; all remaining pages follow
const MAX_CONCURRENT_REPO_PAGES: usize = 8;
const BRANCHES_PER_PAGE: usize = 100;

/// Production [`GithubDirectory`] calling GitHub's installation APIs with
/// short-lived read-only installation tokens minted by [`Broker`].
#[derive(Debug, Clone)]
pub struct LiveGithubDirectory {
    vault: Vault,
    apps: Apps,
    broker: Arc<Broker>,
    client: reqwest::Client,
    api_base: String,
    repos_cache: Cache<(Uuid7, u64), Arc<CachedRepos>>,
}

impl LiveGithubDirectory {
    /// Creates a GitHub discovery directory over the shared vault, app
    /// store, credential broker, and HTTP client.
    #[must_use]
    pub fn new(vault: Vault, apps: Apps, broker: Arc<Broker>, client: reqwest::Client) -> Self {
        Self {
            vault,
            apps,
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
            .apps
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
            Outcome::Unconfigured | Outcome::UnknownApp => Err(GithubDiscoveryError::NotConnected),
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
        let dir = self.clone();
        let tenant_owned = tenant.clone();
        let handle_owned = handle.clone();
        let fetched = tokio::spawn(async move {
            dir.repos_cache
                .try_get_with(key, async {
                    tokio::time::timeout(
                        REFRESH_TIMEOUT,
                        dir.fetch_installation_repositories(&tenant_owned, &handle_owned),
                    )
                    .await
                    .map_err(|_elapsed| {
                        GithubDiscoveryError::Unavailable("github_refresh_timeout".to_owned())
                    })?
                })
                .await
                .map_err(|err| (*err).clone())
        })
        .await
        .map_err(|_join| {
            GithubDiscoveryError::Unavailable("github_refresh_aborted".to_owned())
        })??;
        Ok((fetched, installation_id, handle))
    }

    async fn fetch_installation_repositories(
        &self,
        tenant: &Uuid7,
        handle: &serde_json::Value,
    ) -> Result<Arc<CachedRepos>, GithubDiscoveryError> {
        let token = Arc::new(self.mint_read_only(tenant, handle).await?);
        let first_url = repo_page_url(&self.api_base, 1)?;
        let first =
            fetch_json::<InstallationRepositoriesBody>(&self.client, first_url, &token).await?;
        let first_len = first.repositories.len();
        let total_count = first.total_count;
        let mut collected = Vec::new();
        push_active_repos(&mut collected, first.repositories);

        if first_len >= REPOS_PER_PAGE {
            if let Some(total) = total_count {
                let last_page = total.div_ceil(REPOS_PER_PAGE);
                if last_page >= 2 {
                    self.fetch_remaining_pages(&token, 2, last_page, &mut collected)
                        .await?;
                }
            } else {
                let mut seen: std::collections::HashSet<String> = collected
                    .iter()
                    .map(|repo| repo.full_name.to_ascii_lowercase())
                    .collect();
                let mut page = 2usize;
                loop {
                    let url = repo_page_url(&self.api_base, page)?;
                    let next =
                        fetch_json::<InstallationRepositoriesBody>(&self.client, url, &token)
                            .await?;
                    let page_len = next.repositories.len();
                    let fresh: Vec<_> = next
                        .repositories
                        .into_iter()
                        .filter(|repo| seen.insert(repo.full_name.to_ascii_lowercase()))
                        .collect();
                    let added_new = !fresh.is_empty();
                    push_active_repos(&mut collected, fresh);
                    if page_len < REPOS_PER_PAGE || !added_new {
                        break;
                    }
                    page += 1;
                }
            }
        }
        Ok(Arc::new(build_cached(collected)))
    }

    async fn fetch_remaining_pages(
        &self,
        token: &Arc<SecretString>,
        start_page: usize,
        last_page: usize,
        collected: &mut Vec<GithubRepository>,
    ) -> Result<(), GithubDiscoveryError> {
        let mut set = JoinSet::new();
        for page in start_page..=last_page {
            if set.len() >= MAX_CONCURRENT_REPO_PAGES
                && let Some(joined) = set.join_next().await
            {
                collect_page_result(joined, collected)?;
            }
            let client = self.client.clone();
            let url = repo_page_url(&self.api_base, page)?;
            let tok = Arc::clone(token);
            set.spawn(async move {
                fetch_json::<InstallationRepositoriesBody>(&client, url, &tok).await
            });
        }
        while let Some(joined) = set.join_next().await {
            collect_page_result(joined, collected)?;
        }
        Ok(())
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
        let Some(branches) =
            fetch_json_optional::<Vec<BranchRow>>(&self.client, url, &token).await?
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

#[cfg(all(test, feature = "test-util"))]
mod test_integration_github;
