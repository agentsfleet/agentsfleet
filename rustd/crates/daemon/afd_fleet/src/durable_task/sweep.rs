//! Periodic sweeper for expired durable tasks (`M266_001` §4).

use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;

use super::{DurableTaskScope, DurableTasks, continuation, row, sql, transaction};
use crate::error::{Result, query};

const CONTEXT: &str = "sweep expired durable tasks";
const SWEEP_BATCH_LIMIT: i64 = 64;

#[derive(sqlx::FromRow)]
struct SweptTask {
    id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    resource_version: i64,
}

#[derive(sqlx::FromRow)]
struct KilledDescendantRun {
    run_id: Option<Uuid7>,
    runner_id: Option<Uuid7>,
}

impl DurableTasks {
    /// Transitions a bounded batch of overdue non-terminal durable tasks to `exhausted`,
    /// cancels their active runs and non-daemon timers, retires obsolete continuations,
    /// and emits `Command::Cancel` and live-tail notifications post-commit (`M266_001` §4).
    ///
    /// # Errors
    /// Reports datastore or row-decoding failures.
    pub async fn sweep_expired(&self) -> Result<usize> {
        let mut connection = transaction::acquire(self.runs.pool()).await?;
        let mut tx = transaction::begin(&mut connection).await?;
        let swept: Vec<SweptTask> = sqlx::query_as(sql::SWEEP_EXPIRED_TASKS)
            .bind(SWEEP_BATCH_LIMIT)
            .bind(DurableTaskState::Exhausted.as_str())
            .fetch_all(&mut *tx)
            .await
            .map_err(query(CONTEXT))?;
        let mut cancelled_runs: Vec<(Uuid7, Option<Uuid7>)> = Vec::new();
        for task in &swept {
            continuation::retire(&mut tx, &task.id).await?;
            afd_cron::TimerStore::cancel_for_task(&mut tx, &task.id).await?;
            let runs: Vec<(Uuid7, Option<Uuid7>)> = sqlx::query_as(sql::CANCEL_ACTIVE_TASK_RUNS)
                .bind(&task.id)
                .bind(&task.fleet_id)
                .bind(crate::run::sql::RUN_STATUS_ACTIVE)
                .fetch_all(&mut *tx)
                .await
                .map_err(query(CONTEXT))?;
            cancelled_runs.extend(runs);
            let descendants: Vec<KilledDescendantRun> =
                sqlx::query_as(crate::subagent::sql::KILL_ALL_DESCENDANTS)
                    .bind(&task.id)
                    .bind(&task.fleet_id)
                    .bind(&task.workspace_id)
                    .bind(af_core::lane::status::CANCELLED)
                    .bind(crate::run::sql::RUN_STATUS_ACTIVE)
                    .bind(af_core::turn::status::CANCELLED)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(query(CONTEXT))?;
            for child in descendants {
                if let Some(run_id) = child.run_id {
                    cancelled_runs.push((run_id, child.runner_id));
                }
            }
        }
        tx.commit().await.map_err(query(CONTEXT))?;
        transaction::recycle(connection);

        for (run_id, runner_id) in cancelled_runs {
            if let Some(runner_id) = runner_id {
                let subject = afd_bus::Subject::RunnerCommand(runner_id.clone());
                let publication = afd_bus::Command::Cancel { run_id }
                    .publish(&self.runs.streams(), &runner_id)
                    .await;
                afd_bus::observe_notification(&subject, publication);
            }
        }
        for task in &swept {
            let scope = DurableTaskScope {
                workspace_id: task.workspace_id.clone(),
                fleet_id: task.fleet_id.clone(),
            };
            if let Ok(version) = row::counter(task.resource_version, "resource version") {
                self.publish_changed(&scope, &task.id, version).await;
            }
            let (event, durable_task_id, state, reason) = (
                "dt_transition",
                task.id.as_str(),
                DurableTaskState::Exhausted.as_str(),
                "expired",
            );
            tracing::info!(event, durable_task_id, state, reason);
        }
        Ok(swept.len())
    }
}
