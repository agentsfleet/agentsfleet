//! Human and fleet-run controls share the fleet thread and retain all cumulative usage.

use af_core::id::Uuid7;
use af_observability::metrics::label::durable_task::DurableTaskOperation;
use af_wire::durable_task::DurableTaskState;
use sqlx::PgConnection;

use super::{
    DurableTaskControl, DurableTaskRefusal, DurableTaskRun, DurableTaskScope, DurableTaskSnapshot,
    DurableTasks, continuation::Continuation, guard, read, row, sql, stop_report::StopReport,
};
use crate::error::{Result, query};

pub(super) const fn operation(control: DurableTaskControl) -> DurableTaskOperation {
    match control {
        DurableTaskControl::Pause => DurableTaskOperation::Pause,
        DurableTaskControl::Resume => DurableTaskOperation::Resume,
        DurableTaskControl::Cancel => DurableTaskOperation::Cancel,
    }
}

const CONTEXT: &str = "control durable task";

#[derive(sqlx::FromRow)]
struct Locked {
    state: String,
    resource_version: i64,
    generation: i64,
    can_resume: bool,
}

enum Auth<'a> {
    Versioned {
        scope: &'a DurableTaskScope,
        expected_tag: &'a str,
        expected_generation: u64,
    },
    RunFence(DurableTaskRun<'a>),
}

pub(super) async fn apply(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    expected_tag: &str,
    expected_generation: u64,
    control: DurableTaskControl,
) -> Result<DurableTaskSnapshot> {
    let continuation = if control == DurableTaskControl::Resume {
        Some(Continuation::read_next(tasks, scope, durable_task_id, CONTEXT).await?)
    } else {
        None
    };
    commit(
        tasks,
        durable_task_id,
        Auth::Versioned {
            scope,
            expected_tag,
            expected_generation,
        },
        control,
        "human_control",
        continuation,
    )
    .await
}

pub(super) async fn apply_from_run(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    durable_task_id: &Uuid7,
    control: DurableTaskControl,
) -> Result<DurableTaskSnapshot> {
    let continuation = if control == DurableTaskControl::Resume {
        match guard::run_scope(tasks.runs.pool(), run).await {
            Ok(scope) => {
                match Continuation::read_next(tasks, &scope, durable_task_id, CONTEXT).await {
                    Ok(wake) => Some(wake),
                    Err(fault) if fault.code() == af_core::error_code::DURABLE_TASK_NOT_FOUND => {
                        None
                    }
                    Err(fault) => return Err(fault),
                }
            }
            Err(fault) if matches!(fault.kind(), crate::error::ErrorKind::RunNotFound) => None,
            Err(fault) => return Err(fault),
        }
    } else {
        None
    };
    commit(
        tasks,
        durable_task_id,
        Auth::RunFence(run),
        control,
        "fleet_control",
        continuation,
    )
    .await
}

async fn commit(
    tasks: &DurableTasks,
    durable_task_id: &Uuid7,
    auth: Auth<'_>,
    control: DurableTaskControl,
    reason: &'static str,
    continuation: Option<Continuation>,
) -> Result<DurableTaskSnapshot> {
    let prepared = match continuation.as_ref() {
        Some(wake) => Some(tasks.turns.prepare(wake.turn()).await?),
        None => None,
    };
    // Cancellation closes the socket, so a blocked statement holds no lock.
    let mut connection = super::transaction::acquire(tasks.runs.pool()).await?;
    let mut transaction = super::transaction::begin(&mut connection).await?;
    let (scope, versioned) = match auth {
        Auth::Versioned {
            scope,
            expected_tag,
            expected_generation,
        } => {
            guard::scope(&mut transaction, scope).await?;
            (scope.clone(), Some((expected_tag, expected_generation)))
        }
        Auth::RunFence(run) => {
            let current = guard::run(&mut transaction, run).await?;
            (
                DurableTaskScope {
                    fleet_id: current.fleet_id,
                    workspace_id: current.workspace_id,
                },
                None,
            )
        }
    };
    let expected_next_generation = continuation.as_ref().map(Continuation::generation);
    let (changed, previous, reply) = transition(
        &mut transaction,
        &scope,
        durable_task_id,
        versioned,
        expected_next_generation,
        control,
    )
    .await?;
    let cancelled_runs = if changed {
        apply_changed(
            tasks,
            &mut transaction,
            &scope,
            durable_task_id,
            control,
            prepared,
            previous,
        )
        .await?
    } else {
        Vec::new()
    };
    let snapshot = read::on(&mut transaction, &scope, durable_task_id).await?;
    let stop = (changed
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
    });
    let stop_inserted = match &stop {
        Some(report) => report.stage(&tasks.turns, &mut transaction).await?,
        None => false,
    };
    transaction.commit().await.map_err(query(CONTEXT))?;
    super::transaction::recycle(connection);
    publish_cancels(tasks, cancelled_runs).await;
    if let Some(report) = stop {
        report.confirm(&tasks.turns, stop_inserted).await;
    }
    if changed {
        publish(
            tasks,
            &scope,
            durable_task_id,
            &snapshot,
            control,
            reason,
            continuation,
        )
        .await;
    }
    Ok(snapshot)
}

async fn apply_changed(
    tasks: &DurableTasks,
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    control: DurableTaskControl,
    prepared: Option<afd_turns::PreparedTurn<'_>>,
    previous: DurableTaskState,
) -> Result<Vec<(Uuid7, Option<Uuid7>)>> {
    super::waits::cancel(transaction, durable_task_id).await?;
    super::continuation::retire(transaction, durable_task_id).await?;
    let cancelled_runs = if matches!(
        control,
        DurableTaskControl::Pause | DurableTaskControl::Cancel
    ) {
        sqlx::query_as(sql::CANCEL_ACTIVE_TASK_RUNS)
            .bind(durable_task_id)
            .bind(&scope.fleet_id)
            .bind(crate::run::sql::RUN_STATUS_ACTIVE)
            .fetch_all(&mut **transaction)
            .await
            .map_err(query(CONTEXT))?
    } else {
        Vec::new()
    };
    if control == DurableTaskControl::Cancel {
        afd_cron::TimerStore::cancel_for_task(transaction, durable_task_id).await?;
    }
    if control == DurableTaskControl::Resume {
        let turn = prepared.ok_or(DurableTaskRefusal::StaleState)?;
        queue(tasks, transaction, durable_task_id, turn, previous).await?;
    }
    Ok(cancelled_runs)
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

async fn transition(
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
    if let Some((expected_tag, expected_generation)) = versioned {
        let tag = read::on(connection, scope, durable_task_id).await?.etag();
        if tag != expected_tag {
            return Err(
                crate::error::ErrorKind::DurableTaskPrecondition { current_etag: tag }.into(),
            );
        }
        if row::counter(locked.generation, "generation")? != expected_generation {
            return Err(conflict(previous));
        }
    }
    let requested = control.requested();
    let changed = previous != requested;
    let reply = if changed {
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
            if !locked.can_resume {
                return Err(DurableTaskRefusal::LimitExhausted.into());
            }
            let next_generation = row::counter(locked.generation, "generation")?
                .checked_add(1)
                .ok_or(DurableTaskRefusal::LimitExhausted)?;
            if expected_next_generation != Some(next_generation) {
                return Err(DurableTaskRefusal::StaleState.into());
            }
        }
        Some(
            update(
                connection,
                scope,
                durable_task_id,
                locked.resource_version,
                control,
            )
            .await?,
        )
    } else {
        None
    };
    Ok((changed, previous, reply))
}

async fn queue(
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

async fn publish(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    durable_task_id: &Uuid7,
    snapshot: &DurableTaskSnapshot,
    control: DurableTaskControl,
    reason: &'static str,
    continuation: Option<Continuation>,
) {
    tasks
        .publish_changed(scope, durable_task_id, snapshot.resource_version)
        .await;
    if let Some(wake) = continuation {
        wake.confirm(tasks).await;
    }
    tracing::info!(
        event = "dt_transition",
        durable_task_id = durable_task_id.as_str(),
        state = control.requested().as_str(),
        reason
    );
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
