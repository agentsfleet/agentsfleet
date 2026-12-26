//! Durable dependency ownership; every wake still uses ordinary turns. The
//! wait lives on its task's row (`fleet.tasks.wait_*`) and is backed by
//! a periodic `wait_recheck` timer in `loops.timers`.

use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use afd_cron::{CancelCondition, NewTimer, TimerStore, TimerType};
use sqlx::{PgConnection, types::Json};

use super::{
    DurableTaskScope,
    github::{BoundPr, status::Snapshot},
};
use crate::{Result, error::query};

mod recheck;
mod recheck_commit;
mod wake;
#[cfg(test)]
mod wake_tests;

pub(in crate::durable_task) use recheck::{recheck_wait, recheck_with_session};
pub(in crate::durable_task) use wake::on_check;
pub use wake::{DeliveredCheck, DurableTaskCheck};

/// Initial sparse fallback delay for dropped-webhook recovery (`60 s`).
/// Healthy webhooks wake the task and cancel this timer before it ever fires.
// limit: DT08
pub(in crate::durable_task) const WAIT_RECHECK_INITIAL_DELAY: Duration = Duration::from_secs(60);

/// Sparse backoff schedule for subsequent `wait_recheck` probes (`5m -> 15m -> 30m`).
// limit: DT08
const WAIT_RECHECK_BACKOFF_SECS: [u64; 3] = [300, 900, 1_800];

/// Number of consecutive sparse probes (`60 s` + `5 m` = 6 min) allowed when GitHub
/// reports zero check runs before concluding the repository runs no checks on this PR.
// limit: DT08
pub(in crate::durable_task) const EMPTY_CHECKS_MAX_PROBES: u32 = 2;

/// Computes the next sparse fallback delay after `fired_count` probes (`1`-based).
#[must_use]
pub const fn wait_recheck_delay(fired_count: u32) -> Duration {
    let secs = match fired_count {
        0 | 1 => WAIT_RECHECK_BACKOFF_SECS[0],
        2 => WAIT_RECHECK_BACKOFF_SECS[1],
        _ => WAIT_RECHECK_BACKOFF_SECS[2],
    };
    Duration::from_secs(secs)
}

pub(in crate::durable_task) async fn arm(
    connection: &mut PgConnection,
    entropy: &Entropy,
    scope: &DurableTaskScope,
    task: &Uuid7,
    target: &BoundPr,
    dependency: &Snapshot,
) -> Result<()> {
    let generation: i64 = sqlx::query_scalar(include_str!("sql/arm.sql"))
        .bind(task)
        .bind(&target.head)
        .bind(Json(&dependency.checks))
        .fetch_one(&mut *connection)
        .await
        .map_err(query("arm exact-head wait before releasing execution"))?;
    TimerStore::cancel_for_task_by_type(&mut *connection, task, TimerType::WaitRecheck).await?;
    let fire_at = clock::after(clock::now(), WAIT_RECHECK_INITIAL_DELAY);
    let prompt = format!("wait_recheck:{generation}");
    TimerStore::insert_on(
        &mut *connection,
        entropy,
        NewTimer {
            id: None,
            workspace_id: Some(&scope.workspace_id),
            fleet_id: Some(&scope.fleet_id),
            thread_id: Some(&scope.fleet_id),
            schedule_id: None,
            durable_task_id: Some(task),
            timer_type: TimerType::WaitRecheck,
            prompt: &prompt,
            fire_at,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: true,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        },
    )
    .await?;
    let (event, durable_task_id, wait_sequence) = (&"dt_wait_armed", task.as_str(), generation);
    tracing::info!(event, durable_task_id, wait_sequence);
    Ok(())
}

pub(in crate::durable_task) async fn record_settled(
    connection: &mut PgConnection,
    task: &Uuid7,
    target: &BoundPr,
    dependency: &Snapshot,
) -> Result<()> {
    sqlx::query(include_str!("sql/record_settled.sql"))
        .bind(task)
        .bind(&target.head)
        .bind(Json(&dependency.checks))
        .execute(&mut *connection)
        .await
        .map_err(query("record settled wait checks before continuation"))?;
    Ok(())
}

pub(in crate::durable_task) async fn cancel(
    connection: &mut PgConnection,
    task: &Uuid7,
) -> Result<()> {
    sqlx::query(include_str!("sql/cancel.sql"))
        .bind(task)
        .execute(&mut *connection)
        .await
        .map_err(query(
            "invalidate previous task wait in the owning transition",
        ))?;
    TimerStore::cancel_for_task_by_type(&mut *connection, task, TimerType::WaitRecheck).await?;
    Ok(())
}
