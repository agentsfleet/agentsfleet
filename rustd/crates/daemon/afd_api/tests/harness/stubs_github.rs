//! Scriptable in-memory GitHub repository & branch directory for HTTP router suites.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use af_core::id::Uuid7;
use afd_api_tenant::services::{
    GithubBranchesPage, GithubDirectory, GithubDiscoveryError, GithubRepositoriesPage,
    GithubRepository,
};

#[derive(Debug, Clone)]
pub(crate) enum GithubState {
    Disconnected,
    ReconnectRequired,
    Unavailable(String),
    Connected {
        repos: Vec<GithubRepository>,
        branches: BTreeMap<String, Vec<String>>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct HarnessGithub {
    state: Arc<RwLock<GithubState>>,
}

impl Default for HarnessGithub {
    fn default() -> Self {
        Self {
            state: Arc::new(RwLock::new(GithubState::Disconnected)),
        }
    }
}

impl HarnessGithub {
    pub(crate) fn set_state(&self, next: GithubState) {
        *self.state.write().expect("github stub lock") = next;
    }

    pub(crate) fn with_repos(
        repos: Vec<GithubRepository>,
        branches: BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            state: Arc::new(RwLock::new(GithubState::Connected { repos, branches })),
        }
    }
}

impl GithubDirectory for HarnessGithub {
    fn list_repositories(
        &self,
        _tenant: &Uuid7,
        _cursor: Option<&str>,
        query: Option<&str>,
    ) -> impl Future<Output = Result<GithubRepositoriesPage, GithubDiscoveryError>> + Send {
        let state = self.state.read().expect("github stub lock").clone();
        let needle = query.map(str::to_ascii_lowercase);
        std::future::ready(match state {
            GithubState::Disconnected => Err(GithubDiscoveryError::NotConnected),
            GithubState::ReconnectRequired => Err(GithubDiscoveryError::ReconnectRequired),
            GithubState::Unavailable(reason) => Err(GithubDiscoveryError::Unavailable(reason)),
            GithubState::Connected { repos, .. } => {
                let items = match needle.as_deref() {
                    Some(q) => repos
                        .into_iter()
                        .filter(|r| r.full_name.to_ascii_lowercase().contains(q))
                        .collect(),
                    None => repos,
                };
                Ok(GithubRepositoriesPage {
                    connected: true,
                    items,
                    next_cursor: None,
                })
            }
        })
    }

    fn list_branches(
        &self,
        _tenant: &Uuid7,
        owner: &str,
        name: &str,
        _cursor: Option<&str>,
    ) -> impl Future<Output = Result<GithubBranchesPage, GithubDiscoveryError>> + Send {
        let target = format!("{owner}/{name}");
        let state = self.state.read().expect("github stub lock").clone();
        std::future::ready(match state {
            GithubState::Disconnected => Err(GithubDiscoveryError::NotConnected),
            GithubState::ReconnectRequired => Err(GithubDiscoveryError::ReconnectRequired),
            GithubState::Unavailable(reason) => Err(GithubDiscoveryError::Unavailable(reason)),
            GithubState::Connected { repos, branches } => {
                match repos
                    .iter()
                    .find(|r| r.full_name.eq_ignore_ascii_case(&target))
                {
                    None => Err(GithubDiscoveryError::UnauthorizedRepository(target)),
                    Some(repo) => {
                        let items = branches
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(&target))
                            .map_or_else(
                                || vec![repo.default_branch.clone()],
                                |(_, list)| list.clone(),
                            );
                        Ok(GithubBranchesPage {
                            default_branch: Some(repo.default_branch.clone()),
                            items,
                            next_cursor: None,
                        })
                    }
                }
            }
        })
    }

    fn verify_repositories(
        &self,
        _tenant: &Uuid7,
        repositories: &[String],
    ) -> impl Future<Output = Result<(), GithubDiscoveryError>> + Send {
        if repositories.is_empty() {
            return std::future::ready(Ok(()));
        }
        let state = self.state.read().expect("github stub lock").clone();
        std::future::ready(match state {
            GithubState::Disconnected => Err(GithubDiscoveryError::NotConnected),
            GithubState::ReconnectRequired => Err(GithubDiscoveryError::ReconnectRequired),
            GithubState::Unavailable(reason) => Err(GithubDiscoveryError::Unavailable(reason)),
            GithubState::Connected { repos, .. } => {
                for wanted in repositories {
                    if !repos
                        .iter()
                        .any(|r| r.full_name.eq_ignore_ascii_case(wanted))
                    {
                        return std::future::ready(Err(
                            GithubDiscoveryError::UnauthorizedRepository(wanted.clone()),
                        ));
                    }
                }
                Ok(())
            }
        })
    }
}
