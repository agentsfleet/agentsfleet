//! Durable dependency ownership; every wake still uses ordinary turns. The
//! wait lives on its task's row (`fleet.durable_tasks.wait_*`) and is backed by
//! a periodic `wait_recheck` timer in `thread.timers` (`M266_001` §4).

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

mod wake;
#[cfg(test)]
mod wake_tests;

pub use wake::{DeliveredCheck, DurableTaskCheck};
pub(in crate::durable_task) use wake::{on_check, on_recheck, recheck_wait};

/// Default interval between out-of-tx `wait_recheck` fallback reads (`M266_001` §4).
pub(in crate::durable_task) const WAIT_RECHECK_INTERVAL: Duration = Duration::from_secs(30);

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
    let fire_at = clock::after(clock::now(), WAIT_RECHECK_INTERVAL);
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
    tracing::info!(
        event = "dt_wait_armed",
        durable_task_id = %task,
        wait_sequence = generation
    );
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
