//! Page-plus-total rows returned by single-statement runner list and history reads.

use af_core::id::Uuid7;

use super::decode::{ItemRow, TurnRow};
use crate::error::{Result, admin_state_malformed};

/// One row of [`crate::sql::runner_view::LIST_RUNNERS_FIRST`] or `LIST_RUNNERS_AFTER`.
///
/// The `LEFT JOIN` against `total` yields one row with `id == None` when the
/// page is empty, preserving the scoped total in the same snapshot.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct PageItemRow {
    pub(super) total: i64,
    id: Option<Uuid7>,
    durable_tasks_enabled: Option<bool>,
    decision_model_id: Option<Uuid7>,
    tenant_id: Option<Uuid7>,
    host_id: Option<String>,
    sandbox_tier: Option<String>,
    status: Option<String>,
    cordon_reason: Option<String>,
    cordoned_at: Option<jiff_sqlx::Timestamp>,
    labels: Option<String>,
    last_seen_at: Option<jiff_sqlx::Timestamp>,
    created_at: Option<jiff_sqlx::Timestamp>,
    checked_at: jiff_sqlx::Timestamp,
    live_run: Option<bool>,
    network_policy: Option<String>,
    registry_allowlist: Option<String>,
    worker_count: Option<i32>,
    capability_report: Option<String>,
    degraded_reason: Option<String>,
    host_cpu_count: Option<i32>,
    host_memory_bytes: Option<i64>,
    host_free_disk_bytes: Option<i64>,
}

impl PageItemRow {
    pub(super) fn into_item(self) -> Result<Option<ItemRow>> {
        let Some(id) = self.id else {
            return Ok(None);
        };
        let required = || admin_state_malformed();
        Ok(Some(ItemRow {
            id,
            durable_tasks_enabled: self.durable_tasks_enabled.ok_or_else(required)?,
            decision_model_id: self.decision_model_id,
            tenant_id: self.tenant_id,
            host_id: self.host_id.ok_or_else(required)?,
            sandbox_tier: self.sandbox_tier.ok_or_else(required)?,
            status: self.status.ok_or_else(required)?,
            cordon_reason: self.cordon_reason,
            cordoned_at: self.cordoned_at,
            labels: self.labels.ok_or_else(required)?,
            last_seen_at: self.last_seen_at.ok_or_else(required)?.to_jiff(),
            created_at: self.created_at.ok_or_else(required)?.to_jiff(),
            checked_at: self.checked_at.to_jiff(),
            live_run: self.live_run.ok_or_else(required)?,
            network_policy: self.network_policy.ok_or_else(required)?,
            registry_allowlist: self.registry_allowlist.ok_or_else(required)?,
            worker_count: self.worker_count.ok_or_else(required)?,
            capability_report: self.capability_report,
            degraded_reason: self.degraded_reason,
            host_cpu_count: self.host_cpu_count,
            host_memory_bytes: self.host_memory_bytes,
            host_free_disk_bytes: self.host_free_disk_bytes,
        }))
    }
}

/// One row of [`crate::sql::runner_view::LIST_EVENTS_FIRST`] or `LIST_EVENTS_AFTER`.
///
/// Zero rows mean the runner does not exist; one row with `id == None` means
/// the runner exists and the page is empty.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct PageTurnRow {
    pub(super) total: i64,
    id: Option<Uuid7>,
    runner_id: Option<Uuid7>,
    event_type: Option<String>,
    created_at: Option<jiff_sqlx::Timestamp>,
    metadata: Option<String>,
}

impl PageTurnRow {
    pub(super) fn into_turn(self) -> Result<Option<TurnRow>> {
        let Some(id) = self.id else {
            return Ok(None);
        };
        let required = || admin_state_malformed();
        Ok(Some(TurnRow {
            id,
            runner_id: self.runner_id.ok_or_else(required)?,
            event_type: self.event_type.ok_or_else(required)?,
            created_at: self.created_at.ok_or_else(required)?.to_jiff(),
            metadata: self.metadata.ok_or_else(required)?,
        }))
    }
}

#[cfg(test)]
#[path = "page_row_tests.rs"]
mod tests;
