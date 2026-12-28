//! Single-statement `UNION ALL` reader and row decoder for [`super::Creations::read`].

use af_core::id::Uuid7;
use af_wire::trigger_verb::TriggerKind;
use afd_approval::{RepositoryRow, RestrictionRow};
use afd_ingress::trigger::TriggerRow;
use jiff_sqlx::Timestamp as StoredInstant;
use sqlx::PgConnection;

use super::Stored;
use crate::Result;
use crate::creation::{CONTEXT, sql};
use crate::error::{ErrorKind, absent, query};

pub(super) const KIND_FLEET: &str = "fleet";
pub(super) const KIND_TRIGGER: &str = "trigger";
pub(super) const KIND_RESTRICTION: &str = "restriction";
pub(super) const KIND_REPOSITORY: &str = "repository";

pub(super) struct FleetDetail {
    pub(super) fleet: Stored,
    pub(super) triggers: Vec<TriggerRow>,
    pub(super) access_restrictions: Vec<RestrictionRow>,
    pub(super) repositories: Vec<RepositoryRow>,
}

/// One discriminated row of [`sql::SELECT_FLEET_DETAIL`].
#[derive(Debug, sqlx::FromRow)]
pub(super) struct DetailRow {
    pub(super) row_kind: String,
    pub(super) fleet_id: Option<Uuid7>,
    pub(super) fleet_name: Option<String>,
    pub(super) fleet_status: Option<String>,
    pub(super) tenant_model_id: Option<Uuid7>,
    pub(super) reasoning_effort: Option<String>,
    pub(super) http_egress: Option<String>,
    pub(super) package_domains: Option<bool>,
    pub(super) resource_version: Option<i64>,
    pub(super) fleet_created_at: Option<StoredInstant>,
    pub(super) fleet_updated_at: Option<StoredInstant>,
    pub(super) memory_reads_workspace: Option<bool>,
    pub(super) memory_publishes_workspace: Option<bool>,
    pub(super) events_processed: Option<i64>,
    pub(super) budget_used_nanos: Option<i64>,
    pub(super) pending_approvals: Option<i64>,
    pub(super) item_id: Option<Uuid7>,
    pub(super) item_created_at: Option<StoredInstant>,
    pub(super) trigger_type: Option<String>,
    pub(super) trigger_source: Option<String>,
    pub(super) trigger_events: Option<Vec<String>>,
    pub(super) trigger_repositories: Option<Vec<String>>,
    pub(super) verifier_scheme: Option<String>,
    pub(super) verifier_header: Option<String>,
    pub(super) secret_name: Option<String>,
    pub(super) channel: Option<String>,
    pub(super) resource_namespace: Option<String>,
    pub(super) resource_name: Option<String>,
    pub(super) pending_gate_id: Option<Uuid7>,
    pub(super) repo_provider: Option<String>,
    pub(super) repo_repository: Option<String>,
    pub(super) repo_base_branch: Option<String>,
}

pub(super) async fn fetch(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<FleetDetail> {
    let rows: Vec<DetailRow> = sqlx::query_as(sql::SELECT_FLEET_DETAIL)
        .bind(fleet)
        .bind(workspace)
        .bind(KIND_FLEET)
        .bind(KIND_TRIGGER)
        .bind(KIND_RESTRICTION)
        .bind(KIND_REPOSITORY)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT))?;
    decode(rows)
}

pub(super) fn decode(rows: Vec<DetailRow>) -> Result<FleetDetail> {
    let mut fleet = None;
    let mut triggers = Vec::new();
    let mut access_restrictions = Vec::new();
    let mut repositories = Vec::new();
    for row in rows {
        match row.row_kind.as_str() {
            KIND_FLEET => fleet = Some(decode_fleet(row)?),
            KIND_TRIGGER => triggers.push(decode_trigger(row)?),
            KIND_RESTRICTION => access_restrictions.push(decode_restriction(row)?),
            KIND_REPOSITORY => repositories.push(decode_repository(row)?),
            _ => return Err(absent("row_kind")),
        }
    }
    let fleet = fleet.ok_or(ErrorKind::NotFound)?;
    Ok(FleetDetail {
        fleet,
        triggers,
        access_restrictions,
        repositories,
    })
}

fn required<T>(value: Option<T>, column: &'static str) -> Result<T> {
    value.ok_or_else(|| absent(column))
}

fn decode_fleet(row: DetailRow) -> Result<Stored> {
    Ok(Stored {
        id: required(row.fleet_id, "fleet_id")?,
        name: required(row.fleet_name, "fleet_name")?,
        status: required(row.fleet_status, "fleet_status")?,
        tenant_model_id: row.tenant_model_id,
        reasoning_effort: row.reasoning_effort,
        http_egress: required(row.http_egress, "http_egress")?,
        package_domains: required(row.package_domains, "package_domains")?,
        resource_version: required(row.resource_version, "resource_version")?,
        created_at: required(row.fleet_created_at, "fleet_created_at")?.to_jiff(),
        updated_at: required(row.fleet_updated_at, "fleet_updated_at")?.to_jiff(),
        memory_reads_workspace: required(row.memory_reads_workspace, "memory_reads_workspace")?,
        memory_publishes_workspace: required(
            row.memory_publishes_workspace,
            "memory_publishes_workspace",
        )?,
        events_processed: required(row.events_processed, "events_processed")?,
        budget_used_nanos: required(row.budget_used_nanos, "budget_used_nanos")?,
        pending_approvals: required(row.pending_approvals, "pending_approvals")?,
    })
}

fn decode_trigger(row: DetailRow) -> Result<TriggerRow> {
    let raw_kind = required(row.trigger_type, "trigger_type")?;
    let trigger_type = TriggerKind::ALL
        .into_iter()
        .find(|kind| kind.as_str() == raw_kind)
        .ok_or_else(|| absent("trigger_type"))?;
    Ok(TriggerRow {
        id: required(row.item_id, "item_id")?,
        trigger_type,
        source: required(row.trigger_source, "trigger_source")?,
        events: row.trigger_events,
        repositories: row.trigger_repositories,
        verifier_scheme: row.verifier_scheme,
        verifier_header: row.verifier_header,
        secret_name: row.secret_name,
        channel: row.channel,
        created_at: required(row.item_created_at, "item_created_at")?.to_jiff(),
    })
}

fn decode_restriction(row: DetailRow) -> Result<RestrictionRow> {
    Ok(RestrictionRow {
        id: required(row.item_id, "item_id")?.into(),
        resource_namespace: required(row.resource_namespace, "resource_namespace")?,
        resource_name: required(row.resource_name, "resource_name")?,
        created_at: required(row.item_created_at, "item_created_at")?.to_jiff(),
        pending_gate_id: row.pending_gate_id.map(Into::into),
    })
}

fn decode_repository(row: DetailRow) -> Result<RepositoryRow> {
    Ok(RepositoryRow {
        id: required(row.item_id, "item_id")?.into(),
        provider: required(row.repo_provider, "repo_provider")?,
        repository: required(row.repo_repository, "repo_repository")?,
        base_branch: row.repo_base_branch,
        created_at: required(row.item_created_at, "item_created_at")?.to_jiff(),
    })
}

#[cfg(test)]
#[path = "read_detail_tests.rs"]
mod tests;
