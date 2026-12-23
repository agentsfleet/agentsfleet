//! `sqlx::FromRow` decoders for `fleet.access_restrictions` statements.

use af_core::id::Uuid7;

use crate::inbox::row::{StoredResolution, StoredWin};
use crate::restriction::RestrictionRow;

#[derive(Debug, sqlx::FromRow)]
pub(crate) struct StoredRestriction {
    pub(crate) id: Option<Uuid7>,
    pub(crate) resource_namespace: Option<String>,
    pub(crate) resource_name: Option<String>,
    pub(crate) actor: Option<String>,
    pub(crate) created_at: Option<jiff_sqlx::Timestamp>,
    pub(crate) pending_gate_id: Option<Uuid7>,
}

impl StoredRestriction {
    pub(crate) fn into_row(self) -> Option<RestrictionRow> {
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
pub(crate) struct InsertedRestriction {
    pub(crate) fleet_exists: bool,
    pub(crate) id: Option<Uuid7>,
    pub(crate) resource_namespace: Option<String>,
    pub(crate) resource_name: Option<String>,
    pub(crate) actor: Option<String>,
    pub(crate) created_at: Option<jiff_sqlx::Timestamp>,
    pub(crate) created: Option<bool>,
}

impl InsertedRestriction {
    pub(crate) fn into_row(self) -> Option<(RestrictionRow, bool)> {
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
pub(crate) struct RestoredRow {
    pub(crate) fleet_exists: bool,
    pub(crate) fleet_archived: bool,
    pub(crate) deleted_id: Option<Uuid7>,
    pub(crate) deleted_namespace: Option<String>,
    pub(crate) deleted_name: Option<String>,
    pub(crate) gate_id: Option<Uuid7>,
    pub(crate) action_id: Option<Uuid7>,
    pub(crate) workspace_id: Option<Uuid7>,
    pub(crate) fleet_id: Option<Uuid7>,
    pub(crate) status: Option<String>,
    pub(crate) resolved_at: Option<jiff_sqlx::Timestamp>,
    pub(crate) resolution: Option<sqlx::types::Json<crate::inbox::row::GateResolution>>,
    pub(crate) detail: Option<String>,
    pub(crate) turn_id: Option<Uuid7>,
    pub(crate) approval_type: Option<String>,
    pub(crate) pending_approvals: Option<i64>,
}

impl RestoredRow {
    pub(crate) fn into_win(self) -> Option<StoredWin> {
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
