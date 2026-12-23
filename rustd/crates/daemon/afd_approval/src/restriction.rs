//! Per-fleet opt-outs of workspace-inherited access (`fleet.access_restrictions`).
//!
//! Workspace apps, host-bound static secrets, and enabled MCP servers are
//! available to every fleet by default. A row in `fleet.access_restrictions`
//! explicitly blocks one `(resource_namespace, resource_name)` on a fleet;
//! deleting that row restores access (and atomically resolves any open
//! `access_restore` approval card through [`crate::Inbox`]).

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_api_wire::approval::{GATE_TYPE_ACCESS_RESTORE, status as approval_status};
use afd_db::Db;
use jiff::Timestamp;

use crate::inbox::Inbox;
use crate::inbox::row::{StoredResolution, StoredWin};
use crate::restriction_sql;
use crate::{Result, error};

const CONTEXT_LIST: &str = "access_restriction.list";
const CONTEXT_CHECK: &str = "access_restriction.check";
const CONTEXT_RESTRICT: &str = "access_restriction.create";
const CONTEXT_RESTORE: &str = "access_restriction.restore";

/// One active access restriction on a fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestrictionRow {
    /// The restriction's own `UUIDv7` identifier.
    pub id: String,
    /// `vault` or `mcp`, from `afd_api_wire::access::namespace`.
    pub resource_namespace: String,
    /// The restricted resource name (`github`, `sandbox-secret`, MCP slug, etc.).
    pub resource_name: String,
    /// Subject who created the restriction.
    pub actor: String,
    /// When the restriction was created.
    pub created_at: Timestamp,
    /// Open `access_restore` approval card id when the fleet asked to lift this
    /// restriction, if any.
    pub pending_gate_id: Option<String>,
}

/// Outcome of creating an access restriction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestrictOutcome {
    /// A new restriction row was written.
    Created(RestrictionRow),
    /// An identical restriction already existed; returned as-is.
    AlreadyRestricted(RestrictionRow),
    /// The workspace holds no fleet by that identifier.
    FleetAbsent,
}

/// Outcome of removing an access restriction (restoring workspace access).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// The restriction was removed (and any open restore card was resolved).
    Restored {
        /// Namespace of the restored resource (`vault` or `mcp`).
        resource_namespace: String,
        /// Name of the restored resource.
        resource_name: String,
    },
    /// No such restriction on that fleet (absent or already removed).
    RestrictionAbsent,
    /// The workspace holds no fleet by that identifier.
    FleetAbsent,
}

/// Store for `fleet.access_restrictions` and its restore approval cards.
#[derive(Debug, Clone)]
pub struct AccessRestrictions {
    database: Db,
    entropy: Entropy,
}

impl AccessRestrictions {
    /// Creates an access-restriction store over `database`, minting ids with `entropy`.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self { database, entropy }
    }

    pub(crate) const fn database(&self) -> &Db {
        &self.database
    }

    pub(crate) const fn entropy(&self) -> &Entropy {
        &self.entropy
    }

    /// Whether `fleet` has an active vault-namespace restriction on `name`.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn is_vault_restricted(&self, fleet: &Uuid7, name: &str) -> Result<bool> {
        let mut connection = self.database.acquire().await?;
        sqlx::query_scalar::<_, bool>(restriction_sql::CHECK_RESTRICTED)
            .bind(fleet)
            .bind(afd_api_wire::access::namespace::VAULT)
            .bind(name)
            .fetch_one(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_CHECK))
    }

    /// Lists every active access restriction on `fleet`, newest first.
    /// Returns `Ok(None)` when `workspace` holds no fleet with that id.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn list(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> Result<Option<Vec<RestrictionRow>>> {
        let mut connection = self.database.acquire().await?;
        let rows =
            sqlx::query_as::<_, StoredRestriction>(restriction_sql::SELECT_FLEET_RESTRICTIONS)
                .bind(fleet)
                .bind(workspace)
                .fetch_all(&mut *connection)
                .await
                .map_err(error::query(CONTEXT_LIST))?;
        if rows.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            rows.into_iter()
                .filter_map(StoredRestriction::into_row)
                .collect(),
        ))
    }

    /// Explicitly restricts `(namespace, name)` on `fleet`.
    /// Idempotent: if already restricted, returns [`RestrictOutcome::AlreadyRestricted`].
    ///
    /// # Errors
    /// Reports a datastore or entropy failure.
    pub async fn restrict(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        namespace: &str,
        name: &str,
        actor: &str,
        now: Timestamp,
    ) -> Result<RestrictOutcome> {
        let id = self.entropy.uuid7(now)?;
        let mut connection = self.database.acquire().await?;
        let row = sqlx::query_as::<_, InsertedRestriction>(restriction_sql::INSERT_RESTRICTION)
            .bind(&id)
            .bind(fleet)
            .bind(workspace)
            .bind(namespace)
            .bind(name)
            .bind(actor)
            .fetch_one(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_RESTRICT))?;
        if !row.fleet_exists {
            return Ok(RestrictOutcome::FleetAbsent);
        }
        if let Some(created_row) = row.into_row() {
            return Ok(if created_row.1 {
                RestrictOutcome::Created(created_row.0)
            } else {
                RestrictOutcome::AlreadyRestricted(created_row.0)
            });
        }
        // Rare concurrent insert race: conflict happened against an in-flight tx
        // not yet visible in the same CTE snapshot; re-read on the same connection.
        let listed =
            sqlx::query_as::<_, StoredRestriction>(restriction_sql::SELECT_FLEET_RESTRICTIONS)
                .bind(fleet)
                .bind(workspace)
                .fetch_all(&mut *connection)
                .await
                .map_err(error::query(CONTEXT_RESTRICT))?;
        Ok(listed
            .into_iter()
            .filter_map(StoredRestriction::into_row)
            .find(|item| item.resource_namespace == namespace && item.resource_name == name)
            .map_or(
                RestrictOutcome::FleetAbsent,
                RestrictOutcome::AlreadyRestricted,
            ))
    }

    /// Removes `restriction` on `fleet`, atomically resolving any open
    /// `access_restore` approval card as approved and resuming its waiting turn
    /// through `inbox`.
    ///
    /// # Errors
    /// Reports a datastore or continuation admission failure.
    pub async fn restore(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        restriction: &Uuid7,
        by: &str,
        inbox: &Inbox,
    ) -> Result<RestoreOutcome> {
        let mut connection = self.database.acquire().await?;
        let row = sqlx::query_as::<_, RestoredRow>(restriction_sql::RESTORE_RESTRICTION)
            .bind(restriction)
            .bind(fleet)
            .bind(workspace)
            .bind(approval_status::APPROVED)
            .bind(by)
            .bind(GATE_TYPE_ACCESS_RESTORE)
            .bind(afd_state::FleetStatus::Archived.as_str())
            .fetch_one(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_RESTORE))?;
        drop(connection);

        let mut row = row;
        if !row.fleet_exists {
            return Ok(RestoreOutcome::FleetAbsent);
        }
        let (Some(resource_namespace), Some(resource_name)) =
            (row.deleted_namespace.take(), row.deleted_name.take())
        else {
            return Ok(RestoreOutcome::RestrictionAbsent);
        };
        if let Some(win) = row.into_win() {
            inbox.complete_won(win).await?;
        }
        Ok(RestoreOutcome::Restored {
            resource_namespace,
            resource_name,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct StoredRestriction {
    id: Option<Uuid7>,
    resource_namespace: Option<String>,
    resource_name: Option<String>,
    actor: Option<String>,
    created_at: Option<jiff_sqlx::Timestamp>,
    pending_gate_id: Option<Uuid7>,
}

impl StoredRestriction {
    fn into_row(self) -> Option<RestrictionRow> {
        Some(RestrictionRow {
            id: self.id?.into(),
            resource_namespace: self.resource_namespace?,
            resource_name: self.resource_name?,
            actor: self.actor?,
            created_at: self.created_at?.to_jiff(),
            pending_gate_id: self.pending_gate_id.map(Into::into),
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct InsertedRestriction {
    fleet_exists: bool,
    id: Option<Uuid7>,
    resource_namespace: Option<String>,
    resource_name: Option<String>,
    actor: Option<String>,
    created_at: Option<jiff_sqlx::Timestamp>,
    created: Option<bool>,
}

impl InsertedRestriction {
    fn into_row(self) -> Option<(RestrictionRow, bool)> {
        Some((
            RestrictionRow {
                id: self.id?.into(),
                resource_namespace: self.resource_namespace?,
                resource_name: self.resource_name?,
                actor: self.actor?,
                created_at: self.created_at?.to_jiff(),
                pending_gate_id: None,
            },
            self.created?,
        ))
    }
}

#[derive(Debug, sqlx::FromRow)]
struct RestoredRow {
    fleet_exists: bool,
    deleted_id: Option<Uuid7>,
    deleted_namespace: Option<String>,
    deleted_name: Option<String>,
    gate_id: Option<Uuid7>,
    action_id: Option<Uuid7>,
    workspace_id: Option<Uuid7>,
    fleet_id: Option<Uuid7>,
    status: Option<String>,
    resolved_at: Option<jiff_sqlx::Timestamp>,
    resolution: Option<sqlx::types::Json<crate::inbox::row::GateResolution>>,
    detail: Option<String>,
    turn_id: Option<Uuid7>,
    approval_type: Option<String>,
    pending_approvals: Option<i64>,
}

impl RestoredRow {
    fn into_win(self) -> Option<StoredWin> {
        let _ = self.deleted_id?;
        Some(StoredWin {
            resolution: StoredResolution {
                gate_id: self.gate_id?,
                action_id: self.action_id?,
                workspace_id: self.workspace_id?,
                fleet_id: self.fleet_id?,
                status: self.status?,
                resolved_at: self.resolved_at?.to_jiff(),
                resolution: self.resolution,
                detail: self.detail?,
                turn_id: self.turn_id,
                approval_type: self.approval_type?,
            },
            pending_approvals: self.pending_approvals?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::RestoreOutcome;

    #[test]
    fn restore_outcomes_stay_distinct() {
        let restored = RestoreOutcome::Restored {
            resource_namespace: "vault".to_owned(),
            resource_name: "github".to_owned(),
        };
        assert_ne!(restored, RestoreOutcome::RestrictionAbsent);
        assert_ne!(restored, RestoreOutcome::FleetAbsent);
        assert_ne!(
            RestoreOutcome::RestrictionAbsent,
            RestoreOutcome::FleetAbsent
        );
    }
}
