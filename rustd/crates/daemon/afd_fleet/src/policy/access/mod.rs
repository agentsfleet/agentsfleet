//! Per-fleet access restrictions (`fleet.access_restrictions`) and configured
//! checkout repositories (`fleet.repositories`).
//!
//! Workspace apps, host-bound static secrets, and enabled MCP servers are
//! inherited by every fleet by default. A row in `fleet.access_restrictions`
//! explicitly opts a fleet out of one `(resource_namespace, resource_name)`.
//! A row in `fleet.repositories` tells the runner which repositories to clone
//! at run start without imposing a separate permission gate.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use af_fleet_runtime::config::{Access, RepositoryBinding};
use afd_api_wire::access::{namespace, provider};
use sqlx::PgConnection;

use crate::error::{Result, query};

const CONTEXT_RESTRICTIONS: &str = "fleet access restrictions";
const CONTEXT_REPOSITORIES: &str = "fleet checkout repositories";

/// Every active access restriction for one fleet.
/// `$1` fleet.
pub const SELECT_RESTRICTIONS: &str = include_str!("sql/select_restrictions.sql");

/// Every configured checkout repository for one fleet.
/// `$1` fleet.
pub const SELECT_REPOSITORIES: &str = include_str!("sql/select_repositories.sql");

/// Whether one `(resource_namespace, resource_name)` is restricted on a fleet.
/// `$1` fleet, `$2` namespace, `$3` name.
pub const CHECK_RESTRICTED: &str = include_str!("sql/check_restricted.sql");

#[derive(Debug, sqlx::FromRow)]
struct RestrictionEntry {
    resource_namespace: String,
    resource_name: String,
}

/// Active per-fleet restrictions split by namespace (`vault` vs `mcp`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restrictions {
    vault: BTreeSet<String>,
    mcp: BTreeSet<String>,
}

impl Restrictions {
    /// A fleet with no restrictions (inherits full workspace access).
    #[must_use]
    pub const fn none() -> Self {
        Self {
            vault: BTreeSet::new(),
            mcp: BTreeSet::new(),
        }
    }

    /// Constructs a restriction set directly for tests.
    #[must_use]
    pub fn from_parts(
        vault: impl IntoIterator<Item = impl Into<String>>,
        mcp: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            vault: vault.into_iter().map(Into::into).collect(),
            mcp: mcp.into_iter().map(Into::into).collect(),
        }
    }

    /// Reads all active restrictions for `fleet` on the caller's connection.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn read_on(connection: &mut PgConnection, fleet: &Uuid7) -> Result<Self> {
        let rows: Vec<RestrictionEntry> = sqlx::query_as(SELECT_RESTRICTIONS)
            .bind(fleet)
            .fetch_all(connection)
            .await
            .map_err(query(CONTEXT_RESTRICTIONS))?;
        let mut vault = BTreeSet::new();
        let mut mcp = BTreeSet::new();
        for row in rows {
            match row.resource_namespace.as_str() {
                namespace::VAULT => {
                    vault.insert(row.resource_name);
                }
                namespace::MCP => {
                    mcp.insert(row.resource_name);
                }
                _ => {}
            }
        }
        Ok(Self { vault, mcp })
    }

    /// Whether the vault resource (connected app or static secret) `name` is restricted.
    #[must_use]
    pub fn is_vault_restricted(&self, name: &str) -> bool {
        self.vault.contains(name)
    }

    /// Whether the MCP server `slug` is restricted.
    #[must_use]
    pub fn is_mcp_restricted(&self, slug: &str) -> bool {
        self.mcp.contains(slug)
    }

    /// Consumes this set and returns all restricted vault resource names.
    #[must_use]
    pub fn into_vault(self) -> BTreeSet<String> {
        self.vault
    }
}

/// Checks whether `(resource_namespace, resource_name)` is restricted on `fleet`.
///
/// # Errors
/// Reports a datastore failure.
pub async fn is_restricted_on(
    connection: &mut PgConnection,
    fleet: &Uuid7,
    resource_namespace: &str,
    resource_name: &str,
) -> Result<bool> {
    sqlx::query_scalar(CHECK_RESTRICTED)
        .bind(fleet)
        .bind(resource_namespace)
        .bind(resource_name)
        .fetch_one(connection)
        .await
        .map_err(query(CONTEXT_RESTRICTIONS))
}

/// One configured checkout repository row.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CheckoutRepo {
    /// Git provider (`github`, `gitlab`, ...).
    pub provider: String,
    /// Qualified repository path (`owner/name`).
    pub repository: String,
    /// Optional base branch.
    pub base_branch: Option<String>,
}

/// Configured checkout repositories for one fleet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutRepositories(Vec<CheckoutRepo>);

impl CheckoutRepositories {
    /// No configured checkout repositories.
    #[must_use]
    pub const fn none() -> Self {
        Self(Vec::new())
    }

    /// Reads configured checkout repositories for `fleet`.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn read_on(connection: &mut PgConnection, fleet: &Uuid7) -> Result<Self> {
        sqlx::query_as::<_, CheckoutRepo>(SELECT_REPOSITORIES)
            .bind(fleet)
            .fetch_all(connection)
            .await
            .map(Self)
            .map_err(query(CONTEXT_REPOSITORIES))
    }

    /// Builds a GitHub checkout [`RepositoryBinding`] from `provider = 'github'`
    /// rows plus any optional `extra_repo` (e.g., from a durable task or PR event),
    /// deriving access from run mode rather than a separate approval layer.
    #[must_use]
    pub fn github_binding(
        &self,
        extra_repo: Option<&str>,
        access: Access,
    ) -> Option<RepositoryBinding> {
        let mut entries: Vec<(String, Option<String>)> = self
            .0
            .iter()
            .filter(|row| row.provider.eq_ignore_ascii_case(provider::GITHUB))
            .map(|row| (row.repository.clone(), row.base_branch.clone()))
            .collect();
        if let Some(repo) = extra_repo.map(str::trim).filter(|repo| !repo.is_empty())
            && !entries
                .iter()
                .any(|(held, _)| held.eq_ignore_ascii_case(repo))
        {
            entries.push((repo.to_owned(), None));
        }
        RepositoryBinding::from_configured(entries, access)
    }
}

#[cfg(test)]
mod tests {
    use af_fleet_runtime::config::Access;

    use super::{CheckoutRepo, CheckoutRepositories, Restrictions};

    #[test]
    fn restrictions_separate_vault_and_mcp_namespaces() {
        let restrictions = Restrictions::from_parts(["github", "sentry"], ["notion-mcp"]);
        assert!(restrictions.is_vault_restricted("github"));
        assert!(restrictions.is_vault_restricted("sentry"));
        assert!(!restrictions.is_vault_restricted("notion-mcp"));
        assert!(restrictions.is_mcp_restricted("notion-mcp"));
        assert!(!restrictions.is_mcp_restricted("github"));
    }

    #[test]
    fn github_binding_projects_github_repos_and_extra_repo() {
        let repos = CheckoutRepositories(vec![
            CheckoutRepo {
                provider: "github".to_owned(),
                repository: "acme/api".to_owned(),
                base_branch: Some("main".to_owned()),
            },
            CheckoutRepo {
                provider: "gitlab".to_owned(),
                repository: "acme/other".to_owned(),
                base_branch: Some("trunk".to_owned()),
            },
        ]);
        let write = repos.github_binding(Some("acme/extra"), Access::Write);
        let Some(write) = write else {
            unreachable!("binding built");
        };
        assert_eq!(
            write
                .repositories()
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>(),
            ["acme/api", "acme/extra"]
        );
        assert_eq!(write.base_for("acme/api"), Some("main"));
        assert_eq!(write.base_for("acme/extra"), None);

        let Some(read) = repos.github_binding(None, Access::Read) else {
            unreachable!("read binding");
        };
        assert_eq!(read.access(), Access::Read);
        assert_eq!(read.bases(), &std::collections::BTreeMap::new());
    }
}
