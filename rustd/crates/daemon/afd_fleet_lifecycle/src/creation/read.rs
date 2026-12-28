//! A fleet as a member of its workspace reads it.

use af_core::id::Uuid7;
use af_fleet_runtime::config::HttpEgress;
use jiff::Timestamp;
use jiff_sqlx::Timestamp as StoredInstant;
use sqlx::PgConnection;

use super::{CONTEXT, Creations, etag, model, sql};
use crate::{
    Access, Result,
    error::{
        ErrorKind, {absent, query},
    },
    person,
    types::SavedFleet,
};

/// [`sql::LOCKED`]'s row, by column name.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct Stored {
    pub(super) id: Uuid7,
    pub(super) name: String,
    pub(super) status: String,
    pub(super) tenant_model_id: Option<Uuid7>,
    pub(super) reasoning_effort: Option<String>,
    pub(super) http_egress: String,
    pub(super) package_domains: bool,
    pub(super) resource_version: i64,
    #[sqlx(try_from = "StoredInstant")]
    created_at: Timestamp,
    #[sqlx(try_from = "StoredInstant")]
    updated_at: Timestamp,
    memory_reads_workspace: bool,
    memory_publishes_workspace: bool,
    events_processed: i64,
    budget_used_nanos: i64,
    pending_approvals: i64,
}

impl Stored {
    /// The row's explicit reasoning effort, if set.
    pub(super) fn effort(&self) -> Result<Option<af_wire::reasoning::Effort>> {
        self.reasoning_effort
            .as_deref()
            .map(|stored| {
                af_wire::reasoning::Effort::parse(stored).ok_or_else(|| absent("reasoning_effort"))
            })
            .transpose()
    }

    /// The row's HTTP egress scope; a spelling this build cannot read is a
    /// stored fault.
    pub(super) fn egress(&self) -> Result<HttpEgress> {
        HttpEgress::parse(&self.http_egress).ok_or_else(|| absent("http_egress"))
    }
}

impl Creations {
    /// Reads `fleet` without a lock: a read that held the fleet row would
    /// stall its intake and every report for its length.
    ///
    /// # Errors
    /// A caller who is not a current member, a fleet outside the workspace,
    /// and datastore failures.
    pub async fn read(&self, access: Access<'_>, fleet: &Uuid7) -> Result<SavedFleet> {
        let mut connection = self.database.acquire().await?;
        person::unlocked(&mut connection, access).await?;
        let row = stored(&mut connection, access.workspace, fleet).await?;
        let triggers = afd_ingress::trigger::list(&mut connection, access.workspace, fleet).await?;
        let access_restrictions =
            afd_approval::AccessRestrictions::list_in(&mut connection, access.workspace, fleet)
                .await?
                .ok_or(ErrorKind::NotFound)?;
        let repositories =
            afd_approval::FleetRepositories::list_in(&mut connection, access.workspace, fleet)
                .await?
                .ok_or(ErrorKind::NotFound)?;
        project(row, triggers, access_restrictions, repositories)
    }
}

/// Locks `fleet`'s row for a write, then reads it under that lock.
pub(super) async fn lock(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<Stored> {
    let locked: Option<Uuid7> = sqlx::query_scalar(sql::LOCK)
        .bind(fleet)
        .bind(workspace)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?;
    locked.ok_or(ErrorKind::NotFound)?;
    stored(connection, workspace, fleet).await
}

/// The fleet with its counters and open gates, as the caller's statement sees it.
pub(super) async fn stored(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<Stored> {
    let row: Option<Stored> = sqlx::query_as(sql::LOCKED)
        .bind(fleet)
        .bind(workspace)
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?;
    row.ok_or_else(|| ErrorKind::NotFound.into())
}

/// The read a create, a read and a change answer with.
pub(super) fn project(
    row: Stored,
    triggers: Vec<afd_ingress::trigger::TriggerRow>,
    access_restrictions: Vec<afd_approval::RestrictionRow>,
    repositories: Vec<afd_approval::RepositoryRow>,
) -> Result<SavedFleet> {
    let http_egress = match row.egress()? {
        HttpEgress::Restricted => af_wire::policy::HttpEgress::Restricted,
        HttpEgress::Public => af_wire::policy::HttpEgress::Public,
    };
    let reasoning_effort = row.effort()?;
    Ok(SavedFleet {
        etag: etag(&row.id, row.resource_version),
        id: row.id,
        name: row.name,
        status: row.status,
        model_ref: model::display_ref(row.tenant_model_id.as_ref()),
        reasoning_effort,
        http_egress,
        package_domains: row.package_domains,
        triggers,
        access_restrictions,
        repositories,
        memory_reads_workspace: row.memory_reads_workspace,
        memory_publishes_workspace: row.memory_publishes_workspace,
        created_at: row.created_at,
        updated_at: row.updated_at,
        events_processed: row.events_processed.to_string(),
        budget_used_nanos: row.budget_used_nanos.to_string(),
        pending_approvals: row.pending_approvals,
    })
}
