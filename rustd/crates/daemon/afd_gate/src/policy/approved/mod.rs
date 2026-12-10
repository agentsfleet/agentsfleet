//! The grants a person approved for a fleet: the one source of what its run
//! may hold.
//!
//! A run is issued exactly the access a person approved when its fleet asked
//! (`afd_approval`'s request and resolve). Pending and revoked grants are
//! absent from [`Approved`] rather than told apart: only `approved` admits
//! anything, and a reader that could see `pending` would be invited to treat
//! it as a maybe.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use af_fleet_runtime::config::RepositoryBinding;
use afd_api_wire::grant::{grant_type, status};
use sqlx::PgConnection;

use crate::error::{Result, query};

/// The integration name a repository-scoped GitHub grant is stored under.
pub const CREDENTIAL_GITHUB: &str = "github";

/// Statement name, for the context a query failure carries.
const CONTEXT_APPROVED: &str = "approved grants";

/// Every grant a person approved for one fleet.
///
/// `$1` fleet, `$2` the approved status.
pub const SELECT_APPROVED_GRANTS: &str = include_str!("sql/select_approved_grants.sql");

/// Every grant name a person explicitly revoked for one fleet.
///
/// `$1` fleet, `$2` the revoked status.
pub const SELECT_REVOKED_GRANTS: &str = include_str!("sql/select_revoked_grants.sql");

/// One approved grant, held under a share lock through the caller's commit.
///
/// `$1` fleet, `$2` name, `$3` the approved status.
pub const HOLD_APPROVED_GRANT: &str = include_str!("sql/hold_approved_grant.sql");

/// One grant a person approved.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ApprovedGrant {
    /// The vault key or integration the fleet asked for.
    pub name: String,
    /// The channel it reaches a run through, from `afd_api_wire::grant::grant_type`.
    pub grant_type: String,
    /// The approved GitHub scope, as the JSON
    /// `af_fleet_runtime::config::RepositoryBinding::recorded` writes.
    pub scope: Option<String>,
}

/// Every grant a person approved for one fleet, ordered by name.
///
/// No `Default`: a fleet holding nothing is [`Approved::none`], a sentence
/// someone wrote on purpose, so a caller that forgot the read cannot get the
/// empty set by accident and never learn it forgot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved(Vec<ApprovedGrant>);

impl Approved {
    /// A fleet a person approved nothing for.
    #[must_use]
    pub const fn none() -> Self {
        Self(Vec::new())
    }

    /// The grants a person approved for `fleet`, read on the caller's
    /// connection.
    ///
    /// # Errors
    /// Reports a statement that would not run.
    pub async fn read_on(connection: &mut PgConnection, fleet: &Uuid7) -> Result<Self> {
        sqlx::query_as::<_, ApprovedGrant>(SELECT_APPROVED_GRANTS)
            .bind(fleet)
            .bind(status::APPROVED)
            .fetch_all(connection)
            .await
            .map(Self)
            .map_err(query(CONTEXT_APPROVED))
    }

    /// Every service or secret name explicitly revoked on `fleet`, read on the
    /// caller's connection.
    ///
    /// # Errors
    /// Reports a statement that would not run.
    pub async fn read_revoked_on(
        connection: &mut PgConnection,
        fleet: &Uuid7,
    ) -> Result<BTreeSet<String>> {
        let rows: Vec<String> = sqlx::query_scalar(SELECT_REVOKED_GRANTS)
            .bind(fleet)
            .bind(status::REVOKED)
            .fetch_all(connection)
            .await
            .map_err(query(CONTEXT_APPROVED))?;
        Ok(rows.into_iter().collect())
    }

    /// Merges non-revoked workspace connected integrations and workspace static
    /// vault secrets into this fleet's approved grant set so workspace setup
    /// grants access directly without per-fleet approval cards.
    ///
    /// Preserves any existing fleet grant (including repository-scoped GitHub
    /// bindings) and honors every explicit per-fleet `revoked` entry.
    #[must_use]
    pub fn with_workspace_defaults(
        mut self,
        revoked: &BTreeSet<String>,
        declared: &afd_credential::secrets::Declared,
    ) -> Self {
        for mintable in declared.mintable() {
            let name = mintable.name.as_ref();
            if !revoked.contains(name) && !self.holds(name, grant_type::INTEGRATION) {
                self.0.push(ApprovedGrant {
                    name: name.to_owned(),
                    grant_type: grant_type::INTEGRATION.to_owned(),
                    scope: None,
                });
            }
        }
        for name in declared.secrets_map().keys() {
            if !revoked.contains(name.as_str()) && !self.holds(name, grant_type::SECRET) {
                self.0.push(ApprovedGrant {
                    name: name.clone(),
                    grant_type: grant_type::SECRET.to_owned(),
                    scope: None,
                });
            }
        }
        self
    }

    /// The distinct approved credential names, for `afd_credential::secrets::declared` to resolve.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.0
            .iter()
            .filter(|grant| {
                matches!(
                    grant.grant_type.as_str(),
                    grant_type::SECRET | grant_type::INTEGRATION
                )
            })
            .map(|grant| grant.name.as_str())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// The host grants a person explicitly approved, distinct from vault names.
    pub(super) fn hosts(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .filter(|grant| grant.grant_type == grant_type::HOST)
            .map(|grant| grant.name.as_str())
    }

    /// Whether `name` was approved as `grant_type`.
    #[must_use]
    pub fn holds(&self, name: &str, grant_type: &str) -> bool {
        self.0
            .iter()
            .any(|grant| grant.name == name && grant.grant_type == grant_type)
    }

    /// The repository binding the approved GitHub scope builds, or `None`
    /// when GitHub is not approved.
    ///
    /// # Errors
    /// A stored scope the parser refuses. The request parsed it before a
    /// person approved it, so this is a row nothing in this daemon writes, and
    /// it fails the run until a person asks for the access again.
    pub fn repository_binding(&self) -> Result<Option<RepositoryBinding>> {
        Ok(self
            .0
            .iter()
            .find(|grant| {
                grant.name == CREDENTIAL_GITHUB && grant.grant_type == grant_type::INTEGRATION
            })
            .and_then(|grant| grant.scope.as_deref())
            .map(RepositoryBinding::parse)
            .transpose()?)
    }
}

/// Built from grants a test or a caller already holds.
impl FromIterator<ApprovedGrant> for Approved {
    fn from_iter<I: IntoIterator<Item = ApprovedGrant>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

/// Holds `fleet`'s approved `kind` grant for `name` through the caller's commit, so a
/// revoke waits for whatever the caller issues under it.
///
/// # Errors
/// Reports a statement that would not run.
pub async fn hold_approved_on(
    connection: &mut PgConnection,
    fleet: &Uuid7,
    name: &str,
    kind: &str,
) -> Result<bool> {
    sqlx::query_scalar::<_, String>(HOLD_APPROVED_GRANT)
        .bind(fleet)
        .bind(name)
        .bind(status::APPROVED)
        .bind(kind)
        .fetch_optional(connection)
        .await
        .map(|held| held.is_some())
        .map_err(query(CONTEXT_APPROVED))
}

#[cfg(test)]
mod tests;
