//! Mid-run usage accounting (`Up::UsageReport`).
//!
//! Liveness belongs to the runner's single host-connection heartbeat
//! (`runner.connections`), so active runs issue zero mid-run `UPDATE`s to
//! `thread.runs` or `thread.threads`. Instead, runners stream each completed
//! model request through [`crate::run::pull::RunService::record_usage_report`],
//! which validates ownership and fencing, prices the lines, records them
//! idempotently, and answers the highest recorded request sequence.

mod usage;
mod usage_tx;

use af_core::id::Uuid7;
use af_wire::usage::LineKind;

use crate::error::{Result, query};
use crate::run::sql;
use crate::run::store::Runs;
use crate::run::usage::Slice;

/// Statement name, for the context a query failure carries.
const CONTEXT_LOAD: &str = "usage report run load";

/// The run a mid-run usage or decision check is about, as the row holds it.
#[derive(Debug, Clone)]
pub struct Renewing {
    /// The `loops.threads` row this attempt executes.
    pub lane_id: Uuid7,
    /// The lane category (`chat`, `task`, `subagent`).
    pub lane_type: String,
    /// A committed Kill survives notification loss and refuses further execution.
    pub cancelled: bool,
    /// The tenant whose balance gates continued execution.
    pub tenant_id: Uuid7,
    /// The fleet whose own ceiling gates it too.
    pub fleet_id: Uuid7,
    /// The workspace the ceiling is scoped in.
    pub workspace_id: Uuid7,
    /// The billing posture resolved at issue.
    pub posture: String,
    /// The provider resolved at issue.
    pub provider: String,
    /// The model resolved at issue.
    pub model: String,
    /// Whether the run is still `active`.
    pub status: String,
    /// Fencing token minted on this run row.
    pub run_fence: i64,
    /// Current live fencing token on the owning lane row.
    pub live_fence: i64,
    /// Currently active attempt recorded on the owning lane row.
    pub live_attempt_id: Option<Uuid7>,
    /// Whether the run's effective host-connection or run deadline is still live.
    pub heartbeat_live: bool,
    /// Whether this run owns a durable task.
    pub is_durable_task: bool,
    /// Current authoritative connection owner recorded on `runner.runners`.
    pub host_connection_id: Option<Uuid7>,
    /// Catalogue version read alongside the run, when available for price caching.
    pub catalogue_version: Option<i64>,
}

struct UsageRead {
    run: Renewing,
    recorded_through: Option<u32>,
}

struct UsageWriteLoad {
    run: Renewing,
    slice: Option<Slice>,
}

impl Runs {
    /// The run `run_id` names, if it belongs to `runner_id`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a row whose identifier
    /// columns are not identifiers.
    pub async fn load_for_renew(
        &self,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let mut connection = self.pool().acquire().await?;
        Self::load_for_renew_on(&mut connection, run_id, runner_id).await
    }

    async fn load_for_usage_read_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<UsageRead>> {
        let found: Option<RunForUsageRead> = sqlx::query_as(sql::renew::SELECT_RUN_FOR_USAGE)
            .bind(run_id)
            .bind(runner_id)
            .bind(LineKind::Model.as_str())
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(UsageRead::from))
    }

    async fn load_for_usage_write_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<UsageWriteLoad>> {
        let found: Option<RunForUsageWrite> =
            sqlx::query_as(sql::renew::SELECT_RUN_FOR_USAGE_WRITE)
                .bind(run_id)
                .bind(runner_id)
                .fetch_optional(connection)
                .await
                .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(UsageWriteLoad::from))
    }

    pub(crate) async fn load_for_renew_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let found: Option<RunForRenew> = sqlx::query_as(sql::renew::SELECT_RUN_FOR_RENEW)
            .bind(run_id)
            .bind(runner_id)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(Renewing::from))
    }
}

/// [`sql::renew::SELECT_RUN_FOR_RENEW`]'s row, retaining native identifiers.
#[derive(sqlx::FromRow)]
struct RunForRenew {
    thread_id: Uuid7,
    thread_type: String,
    cancelled: bool,
    tenant_id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    posture: String,
    provider: String,
    model: String,
    status: String,
    run_fence: i64,
    live_fence: i64,
    live_attempt_id: Option<Uuid7>,
    heartbeat_live: bool,
    is_durable_task: bool,
    host_connection_id: Option<Uuid7>,
    catalogue_version: Option<i64>,
}

/// [`sql::renew::SELECT_RUN_FOR_USAGE`]'s row for empty-line usage reports.
#[derive(sqlx::FromRow)]
struct RunForUsageRead {
    #[sqlx(flatten)]
    base: RunForRenew,
    recorded_through: Option<i64>,
}

/// [`sql::renew::SELECT_RUN_FOR_USAGE_WRITE`]'s row for locked mid-run usage writes.
#[derive(sqlx::FromRow)]
struct RunForUsageWrite {
    #[sqlx(flatten)]
    base: RunForRenew,
    slice_checked_at: jiff_sqlx::Timestamp,
    started_at: jiff_sqlx::Timestamp,
    fleet_name: Option<String>,
    turn_id: Uuid7,
    turn_exists: bool,
}

impl From<RunForRenew> for Renewing {
    fn from(row: RunForRenew) -> Self {
        Self {
            lane_id: row.thread_id,
            lane_type: row.thread_type,
            cancelled: row.cancelled,
            tenant_id: row.tenant_id,
            fleet_id: row.fleet_id,
            workspace_id: row.workspace_id,
            posture: row.posture,
            provider: row.provider,
            model: row.model,
            status: row.status,
            run_fence: row.run_fence,
            live_fence: row.live_fence,
            live_attempt_id: row.live_attempt_id,
            heartbeat_live: row.heartbeat_live,
            is_durable_task: row.is_durable_task,
            host_connection_id: row.host_connection_id,
            catalogue_version: row.catalogue_version,
        }
    }
}

impl From<RunForUsageRead> for UsageRead {
    fn from(row: RunForUsageRead) -> Self {
        Self {
            run: Renewing::from(row.base),
            recorded_through: row
                .recorded_through
                .map(|seq| u32::try_from(seq.max(0)).unwrap_or(u32::MAX)),
        }
    }
}

impl From<RunForUsageWrite> for UsageWriteLoad {
    fn from(row: RunForUsageWrite) -> Self {
        let run = Renewing::from(row.base);
        let slice = row.turn_exists.then(|| Slice {
            runtime_seq: 0,
            checked_at: row.slice_checked_at.to_jiff(),
            started_at: row.started_at.to_jiff(),
            runtime_ms: 0,
            tenant_id: run.tenant_id.clone(),
            workspace_id: run.workspace_id.clone(),
            fleet_id: run.fleet_id.clone(),
            fleet_name: row.fleet_name,
            turn_id: row.turn_id,
        });
        Self { run, slice }
    }
}
