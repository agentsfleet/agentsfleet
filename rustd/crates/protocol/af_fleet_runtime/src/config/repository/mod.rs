//! Checkout repositories assembled from `fleet.repositories`, paired with
//! run-mode [`Access`] and each repository's hosting provider.

use std::collections::BTreeMap;

/// How far a run's repository credentials reach.
pub use crate::config::raw::Access;

const DEFAULT_PROVIDER: &str = "github";

/// Repositories a run checks out, how far its run mode reaches, their git
/// providers, and any named base branch per repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryBinding {
    /// The repositories, as `owner/name`.
    repositories: Box<[Box<str>]>,
    /// How far the run's credentials reach.
    access: Access,
    /// Optional base branch per repository, keyed by its stored spelling.
    /// Always empty for [`Access::Read`].
    bases: BTreeMap<Box<str>, Box<str>>,
    /// Git hosting provider (`github`, `gitlab`, ...) per repository.
    providers: BTreeMap<Box<str>, Box<str>>,
    /// Optional connector-supplied git clone origin URL per repository (for
    /// self-hosted / private instances like self-hosted GitLab, GitHub Enterprise,
    /// or `code.storage`).
    origins: BTreeMap<Box<str>, Box<str>>,
}

impl RepositoryBinding {
    /// The repositories, as `owner/name`.
    #[must_use]
    pub fn repositories(&self) -> &[Box<str>] {
        &self.repositories
    }

    /// The access level alone, for readers that scope by it.
    #[must_use]
    pub const fn access(&self) -> Access {
        self.access
    }

    /// The named base branch for `repository`, compared without case.
    #[must_use]
    pub fn base_for(&self, repository: &str) -> Option<&str> {
        self.bases
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map(|(_, base)| base.as_ref())
    }

    /// Every repository with an explicitly named base branch.
    #[must_use]
    pub const fn bases(&self) -> &BTreeMap<Box<str>, Box<str>> {
        &self.bases
    }

    /// Every repository's hosting provider (`github`, `gitlab`, ...).
    #[must_use]
    pub const fn providers(&self) -> &BTreeMap<Box<str>, Box<str>> {
        &self.providers
    }

    /// Optional connector-supplied clone origin URLs per repository.
    #[must_use]
    pub const fn origins(&self) -> &BTreeMap<Box<str>, Box<str>> {
        &self.origins
    }

    /// Connector-supplied clone origin URL for `repository`, if any.
    #[must_use]
    pub fn origin_for(&self, repository: &str) -> Option<&str> {
        self.origins
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map(|(_, origin)| origin.as_ref())
    }

    /// The hosting provider for `repository`, compared without case.
    #[must_use]
    pub fn provider_for(&self, repository: &str) -> &str {
        self.providers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map_or(DEFAULT_PROVIDER, |(_, provider)| provider.as_ref())
    }

    /// Builds a checkout binding from configured `(provider, repository, base_branch)`
    /// rows and a run-mode [`Access`] level. Returns `None` when `entries` is empty.
    #[must_use]
    pub fn from_configured(
        entries: impl IntoIterator<Item = (String, String, Option<String>)>,
        access: Access,
    ) -> Option<Self> {
        Self::from_configured_with_origins(
            entries
                .into_iter()
                .map(|(provider, repo, base)| (provider, repo, base, None)),
            access,
        )
    }

    /// Builds a checkout binding from configured
    /// `(provider, repository, base_branch, origin)` rows and a run-mode [`Access`].
    #[must_use]
    pub fn from_configured_with_origins(
        entries: impl IntoIterator<Item = (String, String, Option<String>, Option<String>)>,
        access: Access,
    ) -> Option<Self> {
        let mut repositories: Vec<Box<str>> = Vec::new();
        let mut bases: BTreeMap<Box<str>, Box<str>> = BTreeMap::new();
        let mut providers: BTreeMap<Box<str>, Box<str>> = BTreeMap::new();
        let mut origins: BTreeMap<Box<str>, Box<str>> = BTreeMap::new();
        for (provider, repository, base_branch, origin) in entries {
            let trimmed = repository.trim();
            let provider = provider.trim();
            if trimmed.is_empty() || provider.is_empty() {
                continue;
            }
            let key = repositories
                .iter()
                .find(|held| held.eq_ignore_ascii_case(trimmed))
                .cloned()
                .unwrap_or_else(|| {
                    let key: Box<str> = Box::from(trimmed);
                    repositories.push(key.clone());
                    key
                });
            let provider_lower: Box<str> = Box::from(provider.to_ascii_lowercase());
            let provider_changed = providers
                .insert(key.clone(), provider_lower.clone())
                .is_some_and(|previous| previous != provider_lower);
            if let Some(url) = origin
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
            {
                origins.insert(key.clone(), Box::from(url));
            } else {
                origins.remove(&key);
            }
            if provider_changed {
                bases.remove(&key);
            }
            if access == Access::Write
                && let Some(branch) = base_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|b| !b.is_empty())
            {
                bases.insert(key, Box::from(branch));
            }
        }
        if repositories.is_empty() {
            return None;
        }
        Some(Self {
            repositories: repositories.into_boxed_slice(),
            access,
            bases,
            providers,
            origins,
        })
    }
}

#[cfg(test)]
mod tests;
