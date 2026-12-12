//! Human and fleet-run controls share the fleet thread and retain all cumulative usage.

use af_core::id::Uuid7;
use af_observability::metrics::label::durable_task::DurableTaskOperation;
use af_wire::durable_task::DurableTaskState;

use super::control_ops::{CONTEXT, build_stop_report, publish_after_commit, queue, transition};
use super::{
    DurableTaskControl, DurableTaskRefusal, DurableTaskRun, DurableTaskScope, DurableTaskSnapshot,
    DurableTasks, continuation::Continuation, guard, read, sql,
};
use crate::error::{Result, query, run_not_found};

pub(super) const fn operation(control: DurableTaskControl) -> DurableTaskOperation {
    match control {
        DurableTaskControl::Pause => DurableTaskOperation::Pause,
        DurableTaskControl::Resume => DurableTaskOperation::Resume,
        DurableTaskControl::Cancel => DurableTaskOperation::Cancel,
    }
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

async fn authorize_scope<'a>(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    auth: Auth<'a>,
) -> Result<(DurableTaskScope, Option<(&'a str, u64)>)> {
    match auth {
        Auth::Versioned {
            scope,
            expected_tag,
            expected_generation,
        } => {
            guard::scope(transaction, scope).await?;
            Ok((scope.clone(), Some((expected_tag, expected_generation))))
        }
        Auth::RunFence(run) => {
            let (fleet_id, workspace_id): (Uuid7, Uuid7) = sqlx::query_as(sql::RUN_SCOPE)
                .bind(run.run_id)
                .bind(run.runner_id)
                .fetch_optional(&mut **transaction)
                .await
                .map_err(query(CONTEXT))?
                .ok_or_else(run_not_found)?;
            let scope = DurableTaskScope {
                workspace_id,
                fleet_id,
            };
            // Lock workspace -> fleet -> all fleet threads in canonical `id` order
            // before `guard::run` locks the caller's run, serializing cross-task
            // controls against `commit_report` without AB-BA cycles.
            guard::scope(transaction, &scope).await?;
            let current = guard::run(transaction, run).await?;
            Ok((
                DurableTaskScope {
                    fleet_id: current.fleet_id,
                    workspace_id: current.workspace_id,
                },
                None,
            ))
        }
    }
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
    let mut connection = super::transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = super::transaction::begin(&mut connection).await?;
    let (scope, snapshot, cancelled_runs, stop, changed) = run_transition_tx(
        tasks,
        &mut tx,
        durable_task_id,
        auth,
        control,
        reason,
        continuation.as_ref().map(Continuation::generation),
        prepared,
    )
    .await?;
    tx.commit().await.map_err(query(CONTEXT))?;
    super::transaction::recycle(connection);
    let post = super::control_ops::PostCommit {
        scope: &scope,
        durable_task_id,
        snapshot: &snapshot,
        control,
        reason,
        continuation,
        cancelled_runs,
        stop,
        changed,
    };
    publish_after_commit(tasks, post).await;
    Ok(snapshot)
}

#[expect(
    clippy::too_many_arguments,
    reason = "transactional control step takes the transaction and pre-validated request context"
)]
async fn run_transition_tx(
    tasks: &DurableTasks,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    durable_task_id: &Uuid7,
    auth: Auth<'_>,
    control: DurableTaskControl,
    reason: &'static str,
    next_gen: Option<u64>,
    prepared: Option<afd_turns::PreparedTurn<'_>>,
) -> Result<(
    DurableTaskScope,
    DurableTaskSnapshot,
    Vec<(Uuid7, Option<Uuid7>)>,
    Option<(super::stop_report::StopReport, bool)>,
    bool,
)> {
    let (scope, versioned) = authorize_scope(tx, auth).await?;
    lock_active_task_runs_if_stopping(tx, durable_task_id, &scope, control).await?;
    let (changed, previous, reply) =
        transition(tx, &scope, durable_task_id, versioned, next_gen, control).await?;
    let cancelled_runs = if changed {
        apply_changed(
            tasks,
            tx,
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
    let snapshot = read::on(tx, &scope, durable_task_id).await?;
    let stop = stage_stop(
        tasks,
        tx,
        (&scope, durable_task_id, &snapshot),
        (control, reason, changed, reply),
    )
    .await?;
    Ok((scope, snapshot, cancelled_runs, stop, changed))
}

type ReplyTarget = Option<(Option<String>, Option<String>)>;

/// Pre-locks active task runs before `LOCK_DURABLE_TASK` on Pause/Cancel so
/// control transactions follow the global `loops.runs -> fleet.durable_tasks` order.
async fn lock_active_task_runs_if_stopping(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    durable_task_id: &Uuid7,
    scope: &DurableTaskScope,
    control: DurableTaskControl,
) -> Result<()> {
    if matches!(
        control,
        DurableTaskControl::Pause | DurableTaskControl::Cancel
    ) {
        sqlx::query_scalar::<_, Uuid7>(sql::LOCK_ACTIVE_TASK_RUNS)
            .bind(durable_task_id)
            .bind(&scope.fleet_id)
            .bind(crate::run::sql::RUN_STATUS_ACTIVE)
            .fetch_all(&mut **tx)
            .await
            .map_err(query(CONTEXT))?;
    }
    Ok(())
}

async fn stage_stop(
    tasks: &DurableTasks,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    subject: (&DurableTaskScope, &Uuid7, &DurableTaskSnapshot),
    meta: (DurableTaskControl, &'static str, bool, ReplyTarget),
) -> Result<Option<(super::stop_report::StopReport, bool)>> {
    let Some(report) = build_stop_report(
        subject.0, subject.1, subject.2, meta.0, meta.1, meta.2, meta.3,
    ) else {
        return Ok(None);
    };
    let inserted = report.stage(&tasks.turns, tx).await?;
    Ok(Some((report, inserted)))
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
