//! Transaction transition, run cancellation, and post-commit publication helpers
//! for durable task control operations.

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use sqlx::PgConnection;

use super::{
    DurableTaskControl, DurableTaskRefusal, DurableTaskScope, DurableTaskSnapshot, DurableTasks,
    continuation::Continuation, read, row, sql, stop_report::StopReport,
};
use crate::error::{Result, query};

pub(super) const CONTEXT: &str = "control durable task";

#[derive(sqlx::FromRow)]
struct Locked {
    state: String,
    resource_version: i64,
    generation: i64,
}

pub(super) async fn transition(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    versioned: Option<(&str, u64)>,
    expected_next_generation: Option<u64>,
    control: DurableTaskControl,
) -> Result<(
    bool,
    DurableTaskState,
    Option<(Option<String>, Option<String>)>,
)> {
    let locked: Locked = sqlx::query_as(sql::LOCK_DURABLE_TASK)
        .bind(durable_task_id)
        .bind(&scope.fleet_id)
        .bind(&scope.workspace_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query(CONTEXT))?
        .ok_or(DurableTaskRefusal::NotFound)?;
    let previous = row::state(&locked.state)?;
    check_versioned(
        connection,
        scope,
        durable_task_id,
        &locked,
        previous,
        versioned,
    )
    .await?;
    let changed = previous != control.requested();
    if !changed {
        return Ok((false, previous, None));
    }
    validate_transition(&locked, previous, expected_next_generation, control)?;
    let reply = update(
        connection,
        scope,
        durable_task_id,
        locked.resource_version,
        control,
    )
    .await?;
    Ok((true, previous, Some(reply)))
}

async fn check_versioned(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    locked: &Locked,
    previous: DurableTaskState,
    versioned: Option<(&str, u64)>,
) -> Result<()> {
    let Some((expected_tag, expected_generation)) = versioned else {
        return Ok(());
    };
    let tag = read::on(connection, scope, durable_task_id).await?.etag();
    if tag != expected_tag {
        return Err(crate::error::ErrorKind::DurableTaskPrecondition { current_etag: tag }.into());
    }
    if row::counter(locked.generation, "generation")? != expected_generation {
        return Err(conflict(previous));
    }
    Ok(())
}

fn validate_transition(
    locked: &Locked,
    previous: DurableTaskState,
    expected_next_generation: Option<u64>,
    control: DurableTaskControl,
) -> Result<()> {
    if previous.is_terminal()
        || (control == DurableTaskControl::Resume
            && !matches!(
                previous,
                DurableTaskState::Paused | DurableTaskState::Blocked
            ))
    {
        return Err(conflict(previous));
    }
    if control == DurableTaskControl::Resume {
        let next_generation = row::counter(locked.generation, "generation")?
            .checked_add(1)
            .ok_or(DurableTaskRefusal::LimitExhausted)?;
        if expected_next_generation != Some(next_generation) {
            return Err(DurableTaskRefusal::StaleState.into());
        }
    }
    Ok(())
}

pub(super) async fn queue(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    durable_task_id: &Uuid7,
    prepared: afd_turns::PreparedTurn<'_>,
    previous: DurableTaskState,
) -> Result<()> {
    let admitted = tasks
        .turns
        .stage_for_lane(&mut *connection, prepared, durable_task_id)
        .await
        .map_err(|source| crate::error::ErrorKind::DurableTaskControlTurn {
            state: previous,
            source,
        })?;
    let bound = sqlx::query(sql::BIND_TURN)
        .bind(durable_task_id)
        .bind(&admitted.stored.id)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::IDLE)
        .execute(&mut *connection)
        .await
        .map_err(query(CONTEXT))?;
    if bound.rows_affected() != 1 {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(())
}

pub(super) fn build_stop_report(
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    snapshot: &DurableTaskSnapshot,
    control: DurableTaskControl,
    reason: &'static str,
    changed: bool,
    reply: Option<(Option<String>, Option<String>)>,
) -> Option<StopReport> {
    (changed
        && matches!(
            control,
            DurableTaskControl::Pause | DurableTaskControl::Cancel
        ))
    .then(|| {
        let (reply_provider, reply_address) = reply.unwrap_or((None, None));
        StopReport {
            scope: scope.clone(),
            durable_task_id: durable_task_id.clone(),
            title: snapshot.context.title.to_string(),
            generation: snapshot.context.generation,
            state: control.requested().as_str(),
            reason: Some(reason.to_owned()),
            summary: None,
            reply_provider,
            reply_address,
        }
    })
}

pub(super) struct PostCommit<'a> {
    pub(super) scope: &'a DurableTaskScope,
    pub(super) durable_task_id: &'a Uuid7,
    pub(super) snapshot: &'a DurableTaskSnapshot,
    pub(super) control: DurableTaskControl,
    pub(super) reason: &'static str,
    pub(super) continuation: Option<Continuation>,
    pub(super) cancelled_runs: Vec<(Uuid7, Option<Uuid7>)>,
    pub(super) stop: Option<(StopReport, bool)>,
    pub(super) changed: bool,
}

pub(super) async fn publish_after_commit(tasks: &DurableTasks, post: PostCommit<'_>) {
    publish_cancels(tasks, post.cancelled_runs).await;
    if let Some((report, inserted)) = post.stop {
        report.confirm(&tasks.turns, inserted).await;
    }
    if post.changed {
        super::checkpoint::wake_maintenance(&tasks.runs.streams()).await;
        tasks
            .publish_changed(
                post.scope,
                post.durable_task_id,
                post.snapshot.resource_version,
            )
            .await;
        if let Some(wake) = post.continuation {
            wake.confirm(tasks).await;
        }
        let event = "dt_transition";
        let durable_task_id = post.durable_task_id.as_str();
        let state = post.control.requested().as_str();
        let reason = post.reason;
        tracing::info!(event, durable_task_id, state, reason);
    }
}

async fn publish_cancels(tasks: &DurableTasks, cancelled_runs: Vec<(Uuid7, Option<Uuid7>)>) {
    for (run_id, runner_id) in cancelled_runs {
        if let Some(runner_id) = runner_id {
            let subject = afd_bus::Subject::RunnerCommand(runner_id.clone());
            let publication = afd_bus::Command::Cancel { run_id }
                .publish(&tasks.runs.streams(), &runner_id)
                .await;
            afd_bus::observe_notification(&subject, publication);
        }
    }
}

async fn update(
    connection: &mut PgConnection,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    version: i64,
    control: DurableTaskControl,
) -> Result<(Option<String>, Option<String>)> {
    // `transition` holds the row's lock, so the version it read is still current.
    let (_id, reply_provider, reply_address): (Uuid7, Option<String>, Option<String>) =
        sqlx::query_as(sql::CONTROL)
            .bind(durable_task_id)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .bind(control.requested().as_str())
            .bind(i64::from(control != DurableTaskControl::Resume))
            .bind(control == DurableTaskControl::Cancel)
            .bind(version)
            .fetch_one(connection)
            .await
            .map_err(query(CONTEXT))?;
    Ok((reply_provider, reply_address))
}

fn conflict(state: DurableTaskState) -> crate::Error {
    crate::error::ErrorKind::DurableTaskControlConflict { state }.into()
}
