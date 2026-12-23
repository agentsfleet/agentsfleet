//! Checkout repositories assembled from `fleet.repositories` and an optional
//! incoming event repository, paired with run-mode [`Access`].

use std::collections::BTreeMap;

/// How far a run's repository credentials reach.
pub use crate::config::raw::Access;

/// Repositories a run checks out, how far its run mode reaches, and any named
/// base branch per repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryBinding {
    /// The repositories, as `owner/name`.
    repositories: Box<[Box<str>]>,
    /// How far the run's credentials reach.
    access: Access,
    /// Optional base branch per repository, keyed by its stored spelling.
    /// Always empty for [`Access::Read`].
    bases: BTreeMap<Box<str>, Box<str>>,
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

    /// Builds a checkout binding from configured `(repository, base_branch)` rows
    /// and a run-mode [`Access`] level. Returns `None` when `entries` is empty.
    #[must_use]
    pub fn from_configured(
        entries: impl IntoIterator<Item = (String, Option<String>)>,
        access: Access,
    ) -> Option<Self> {
        let mut repositories: Vec<Box<str>> = Vec::new();
        let mut bases: BTreeMap<Box<str>, Box<str>> = BTreeMap::new();
        for (repository, base_branch) in entries {
            let trimmed = repository.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(existing) = repositories
                .iter()
                .find(|held| held.eq_ignore_ascii_case(trimmed))
                .cloned()
            {
                if access == Access::Write
                    && let Some(branch) = base_branch
                        .as_deref()
                        .map(str::trim)
                        .filter(|b| !b.is_empty())
                {
                    bases.insert(existing, Box::from(branch));
                }
                continue;
            }
            let key: Box<str> = Box::from(trimmed);
            if access == Access::Write
                && let Some(branch) = base_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|b| !b.is_empty())
            {
                bases.insert(key.clone(), Box::from(branch));
            }
            repositories.push(key);
        }
        if repositories.is_empty() {
            return None;
        }
        Some(Self {
            repositories: repositories.into_boxed_slice(),
            access,
            bases,
        })
    }

    /// Builds a binding directly from its parts for test fixtures.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn from_parts(repositories: Vec<Box<str>>, access: Access, base: Option<&str>) -> Self {
        let bases = match (access, base) {
            (Access::Write, Some(branch)) => repositories
                .iter()
                .map(|repo| (repo.clone(), Box::from(branch)))
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            repositories: repositories.into_boxed_slice(),
            access,
            bases,
        }
    }
}

#[cfg(test)]
mod tests;
