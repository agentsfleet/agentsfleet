//! Existing fleet/run authority, held through the native task transaction.

use af_core::id::Uuid7;
use afd_db::Db;
use sqlx::PgConnection;

use super::{DurableTaskRefusal, DurableTaskRun, DurableTaskScope, sql};
use crate::error::{Result, query, run_not_found, stale_fence};
use crate::run::{sql::RUN_STATUS_ACTIVE, standing::fence_holds};

const CONTEXT: &str = "prove durable task run ownership";

#[derive(Debug, Clone, sqlx::FromRow)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "sqlx FromRow mirrors the SQL guard predicate columns"
)]
pub(super) struct RunRow {
    pub run_id: Uuid7,
    pub fleet_id: Uuid7,
    pub workspace_id: Uuid7,
    pub tenant_id: Uuid7,
    pub source_turn_id: Uuid7,
    pub durable_task_id: Option<Uuid7>,
    pub capable: bool,
    pub durable_task_generation: Option<i64>,
    pub durable_task_stop_generation: Option<i64>,
    pub fence: i64,
    pub live_fence: i64,
    pub live_attempt_id: Option<Uuid7>,
    pub run_active: bool,
    pub runner_matches: bool,
    pub heartbeat_and_person_ok: bool,
    pub fleet_status: String,
    pub fleet_name: String,
    pub decision_snapshot: Option<sqlx::types::Json<af_wire::decision::DecisionAssignment>>,
    pub execution_deadline: Option<jiff_sqlx::Timestamp>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub checked_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub run_expires_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub thread_expires_at: jiff::Timestamp,
}

impl RunRow {
    /// The immutable execution ceiling projected from `loops.runs`.
    pub(super) fn execution_deadline(&self) -> Option<jiff::Timestamp> {
        self.execution_deadline.map(jiff_sqlx::Timestamp::to_jiff)
    }
}

pub(super) async fn run_scope(
    database: &Db,
    presented: DurableTaskRun<'_>,
) -> Result<DurableTaskScope> {
    let mut connection = database.acquire().await?;
    run_scope_on(&mut connection, presented).await
}

pub(super) async fn run_scope_on(
    connection: &mut PgConnection,
    presented: DurableTaskRun<'_>,
) -> Result<DurableTaskScope> {
    let (fleet_id, workspace_id): (Uuid7, Uuid7) = sqlx::query_as(sql::RUN_SCOPE)
        .bind(presented.run_id)
        .bind(presented.runner_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?
        .ok_or_else(run_not_found)?;
    Ok(DurableTaskScope {
        workspace_id,
        fleet_id,
    })
}

pub(super) async fn run(
    connection: &mut PgConnection,
    presented: DurableTaskRun<'_>,
) -> Result<RunRow> {
    locked_run(connection, presented, sql::RUN).await
}

/// Read-only task verbs (replays, input reads, and effect reads) exclude
/// writers without serializing concurrent readers. The caller must end this
/// transaction before attempting a mutation.
pub(super) async fn replay_run(
    connection: &mut PgConnection,
    presented: DurableTaskRun<'_>,
) -> Result<RunRow> {
    locked_run(connection, presented, sql::REPLAY_RUN).await
}

async fn locked_run(
    connection: &mut PgConnection,
    presented: DurableTaskRun<'_>,
    run_lock: &'static str,
) -> Result<RunRow> {
    // Parent-first lock chain (workspace -> fleet -> thread -> run -> clock)
    // runs in one chained statement so fleet deletion cannot deadlock on us
    // and lock-wait expiry is judged after every lock is held.
    let row: RunRow = sqlx::query_as(run_lock)
        .bind(presented.run_id)
        .bind(presented.runner_id)
        .bind(RUN_STATUS_ACTIVE)
        .bind(af_wire::durable_task::CAPABILITY)
        .bind(afd_turns::Producer::SlackMention.as_str())
        .bind(afd_app::Provider::Slack.id())
        .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?
        .ok_or_else(run_not_found)?;
    let attempt_matches = row
        .live_attempt_id
        .as_ref()
        .is_none_or(|live| live == &row.run_id);
    if !row.capable
        || !fence_holds(row.fence, row.live_fence, presented.fencing_token)
        || !attempt_matches
    {
        return Err(stale_fence());
    }
    if !row.run_active || !row.runner_matches || !row.heartbeat_and_person_ok {
        return Err(run_not_found());
    }
    Ok(row)
}

pub(super) async fn scope(connection: &mut PgConnection, scope: &DurableTaskScope) -> Result<()> {
    sqlx::query_scalar::<_, Uuid7>(sql::LOCK_SCOPE_WITH_THREADS)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(connection)
        .await
        .map_err(query(CONTEXT))?
        .ok_or(DurableTaskRefusal::NotFound)?;
    Ok(())
}

pub(super) async fn context(
    connection: &mut PgConnection,
    current: &RunRow,
) -> Result<Option<af_wire::durable_task::DurableTaskContext<'static>>> {
    let Some(task) = &current.durable_task_id else {
        return Ok(None);
    };
    let scope = DurableTaskScope {
        fleet_id: current.fleet_id.clone(),
        workspace_id: current.workspace_id.clone(),
    };
    Ok(Some(
        super::read::on(connection, &scope, task).await?.context,
    ))
}

/// An identifier the runner sent as text: one that is not a `UUIDv7` names no
/// row, so it is refused as not found rather than bound and refused by
/// Postgres.
pub(super) fn wire(text: &str) -> Result<Uuid7> {
    Uuid7::parse(text).map_err(|_text| DurableTaskRefusal::NotFound.into())
}

pub(super) fn id(text: &str, column: &'static str) -> Result<Uuid7> {
    Uuid7::parse(text).map_err(crate::error::row_malformed("fleet.tasks", column))
}
