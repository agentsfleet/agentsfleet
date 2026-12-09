//! Child settlement wakeup, `Ending::Waiting` / boot-failure parent escalation,
//! `share` overlay handback, and durable-task `max_model_nanos` budget rollup.

use af_core::id::Uuid7;
use af_observability::metrics::label::subagent::SubagentMessageDirection;
use af_observability::producers;
use af_wire::durable_task::DurableTaskState;
use af_wire::subagent_verb::ShareOverlay;
use af_wire::turn::TurnKind;
use afd_billing::Nanos;
use jiff::Timestamp;
use sqlx::{Connection as _, PgConnection};

use crate::error::{Result, query};
use crate::run::sql as run_sql;
use crate::run::store::Runs;

use super::{CancelTarget, LaneLineage, SubagentRefusal, sql};

const CONTEXT_ROLLUP: &str = "subagent settle rollup";

/// Notice written into the parent lane's `exec.inbox` when a child settles,
/// escalates a question (`Ending::Waiting`), or fails to boot.
#[derive(Debug, Clone)]
pub struct SettleNotice<'a> {
    /// Child lane identifier that produced this notice.
    pub child_lane_id: &'a Uuid7,
    /// Terminal or waiting outcome (`completed`, `waiting`, `failed`).
    pub status: &'a str,
    /// Human-readable answer, escalated question, or error detail.
    pub message: &'a str,
    /// Optional `share` diff overlay for runner-mediated merge on parent wakeup.
    pub share_overlay: Option<&'a ShareOverlay<'a>>,
    /// Measured model nanos spent in this slice for durable-task budget rollup.
    pub model_nanos: Nanos,
    /// Timestamp used to mint the inbox message `UUIDv7`.
    pub now: Timestamp,
}

/// Boot failure reported when a child subagent's microVM or mirror setup fails
/// before a normal run report can land.
#[derive(Debug, Clone, Copy)]
pub struct SubagentBootFailure<'a> {
    /// Child subagent lane that failed to boot.
    pub child_lane_id: &'a Uuid7,
    /// Failure cause delivered to the parent so it never sleeps forever.
    pub detail: &'a str,
    /// Timestamp for minting the parent wakeup message ID.
    pub now: Timestamp,
}

/// Post-commit actions returned from [`Runs::rollup_subagent_settle`] so the
/// caller publishes bus wakeups and `Down::Cancel` frames only after commit.
#[derive(Debug, Default, Clone)]
pub struct RollupOutcome {
    /// Parent lane to wake via `afd_bus::wake::publish` (when a notice landed).
    pub wake_parent: Option<Uuid7>,
    /// Active `(runner_id, run_id)` pairs to cancel when durable-task
    /// `max_model_nanos` exhausted across the tree.
    pub cancel_targets: Vec<CancelTarget>,
    /// Count of parent timers cancelled early by the child's notice.
    pub cancelled_parent_timers: i64,
    /// Settled subagent tail frame emitted post-commit on `ThreadItems`.
    pub settle_tail: Option<super::SettleTail>,
}

#[derive(Debug, sqlx::FromRow)]
struct DeliveryRow {
    delivered: bool,
    cancelled_timers: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct TaskRollupRow {
    exhausted: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct ActiveAttemptRow {
    run_id: Uuid7,
    runner_id: Uuid7,
}

impl Runs {
    /// Atomically delivers a settled/waiting/failed child's `subagent_msg` into
    /// its parent's `exec.inbox` (cancelling matching `thread.timers` and waking
    /// an idle parent under `FOR NO KEY UPDATE`) and rolls `model_nanos` into
    /// any owning root durable task.
    ///
    /// Runs inside the caller's open transaction so child settlement and parent
    /// wakeup commit atomically with zero lost wakeups under concurrent settle.
    ///
    /// # Errors
    /// Reports entropy or datastore failures; caller rolls back on error.
    pub async fn rollup_subagent_settle(
        &self,
        connection: &mut PgConnection,
        notice: SettleNotice<'_>,
    ) -> Result<RollupOutcome> {
        let Some(lineage) = sqlx::query_as::<_, LaneLineage>(sql::LOAD_LANE_LINEAGE)
            .bind(notice.child_lane_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_ROLLUP))?
        else {
            return Ok(RollupOutcome::default());
        };
        let mut outcome = RollupOutcome::default();

        // Roll measured child model_nanos into owning root durable task if present.
        if let Some(task_id) = lineage.root_durable_task_id()
            && notice.model_nanos.as_i64() > 0
        {
            outcome.cancel_targets = self
                .rollup_durable_task_nanos(
                    connection,
                    &lineage.root_lane_id,
                    &task_id,
                    notice.model_nanos,
                )
                .await?;
            if !outcome.cancel_targets.is_empty() {
                return Ok(outcome);
            }
        }

        // Deliver `subagent_msg` to direct parent lane (cancelling matching timers).
        let Some(parent_lane_id) = lineage.parent_lane_id else {
            return Ok(outcome);
        };
        let msg_id = self.entropy().uuid7(notice.now)?;
        let actor = format!("subagent:{}", lineage.id);
        let role = lineage.role_name.as_deref().unwrap_or("subagent");
        let type_name = lineage
            .subagent_spec
            .as_ref()
            .map_or("research", |spec| spec.0.type_name.as_str());
        let workspace_mode = lineage.workspace_mode.as_deref().unwrap_or("inherit");
        let mut body = serde_json::json!({
            "message": notice.message,
            "child_lane_id": lineage.id.as_str(),
            "role": role,
            "type_name": type_name,
            "workspace_mode": workspace_mode,
            "status": notice.status,
            "direction": SubagentMessageDirection::ChildToParent.as_str(),
        });
        if let Some(overlay) = notice.share_overlay
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert(
                "share_overlay".to_owned(),
                serde_json::to_value(overlay).unwrap_or(serde_json::Value::Null),
            );
        }
        let delivery: DeliveryRow = sqlx::query_as(sql::DELIVER_MESSAGE)
            .bind(&parent_lane_id)
            .bind(&lineage.fleet_id)
            .bind(&lineage.workspace_id)
            .bind(&msg_id)
            .bind(TurnKind::SubagentMsg.as_str())
            .bind(&actor)
            .bind(af_core::turn::status::RECEIVED)
            .bind(sqlx::types::Json(&body))
            .bind(af_core::lane::status::CANCELLED)
            .bind(af_core::timer::cancel_condition::ANY)
            .bind(af_core::timer::cancel_condition::SENDER)
            .bind(&lineage.id)
            .bind(af_core::lane::status::IDLE)
            .fetch_one(&mut *connection)
            .await
            .map_err(query(CONTEXT_ROLLUP))?;
        if delivery.delivered {
            outcome.wake_parent = Some(parent_lane_id.clone());
            outcome.cancelled_parent_timers = delivery.cancelled_timers;
            outcome.settle_tail = Some(super::SettleTail {
                fleet_id: lineage.fleet_id,
                turn_id: msg_id,
                parent_lane_id,
                child_lane_id: lineage.id,
                role: role.to_owned(),
                workspace_mode: workspace_mode.to_owned(),
                status: notice.status.to_owned(),
            });
        }
        Ok(outcome)
    }

    /// Rolls `model_nanos` into `task_id`; if `used_model_nanos >= max_model_nanos`,
    /// cancels the entire lane tree rooted at `root_lane_id` and returns every
    /// active `(runner_id, run_id)` needing `Down::Cancel`.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub async fn rollup_durable_task_nanos(
        &self,
        connection: &mut PgConnection,
        root_lane_id: &Uuid7,
        task_id: &Uuid7,
        model_nanos: Nanos,
    ) -> Result<Vec<CancelTarget>> {
        let Some(row) = sqlx::query_as::<_, TaskRollupRow>(sql::ROLLUP_DURABLE_TASK_USAGE)
            .bind(task_id)
            .bind(model_nanos.as_i64())
            .bind(DurableTaskState::Exhausted.as_str())
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_ROLLUP))?
        else {
            return Ok(Vec::new());
        };
        if !row.exhausted {
            return Ok(Vec::new());
        }
        let active: Vec<ActiveAttemptRow> = sqlx::query_as(sql::KILL_ROOT_AND_DESCENDANTS)
            .bind(root_lane_id)
            .bind(af_core::lane::status::CANCELLED)
            .bind(run_sql::RUN_STATUS_ACTIVE)
            .bind(af_core::turn::status::CANCELLED)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_ROLLUP))?;
        Ok(active
            .into_iter()
            .map(|row| CancelTarget {
                runner_id: row.runner_id,
                run_id: row.run_id,
            })
            .collect())
    }

    /// Marks a subagent child lane as failed after a microVM or mirror boot
    /// failure and atomically wakes its parent with an error `subagent_msg` so
    /// sleeping parents never wedge.
    ///
    /// # Errors
    /// Reports missing lanes or datastore failures.
    pub async fn report_subagent_boot_failure(
        &self,
        failure: SubagentBootFailure<'_>,
    ) -> Result<RollupOutcome> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_ROLLUP))?;
        let updated = sqlx::query(sql::MARK_LANE_FAILED)
            .bind(failure.child_lane_id)
            .bind(af_core::lane::status::FAILED)
            .execute(&mut *tx)
            .await
            .map_err(query(CONTEXT_ROLLUP))?;
        if updated.rows_affected() == 0 {
            return Err(SubagentRefusal::LaneNotFound.into());
        }
        let outcome = self
            .rollup_subagent_settle(
                &mut tx,
                SettleNotice {
                    child_lane_id: failure.child_lane_id,
                    status: af_core::lane::status::FAILED,
                    message: failure.detail,
                    share_overlay: None,
                    model_nanos: Nanos::ZERO,
                    now: failure.now,
                },
            )
            .await?;
        tx.commit().await.map_err(query(CONTEXT_ROLLUP))?;
        self.publish_rollup_outcome(&outcome).await;
        Ok(outcome)
    }

    /// Emits post-commit parent wakeups, metrics, and `Down::Cancel` commands.
    pub async fn publish_rollup_outcome(&self, outcome: &RollupOutcome) {
        if let Some(parent_id) = &outcome.wake_parent {
            producers::fleet::subagent::messaged(SubagentMessageDirection::ChildToParent);
            afd_bus::wake::publish(&self.streams(), parent_id.clone()).await;
        }
        if !outcome.cancel_targets.is_empty() {
            super::kill::publish_cancels(self, &outcome.cancel_targets).await;
        }
        if let Some(tail) = &outcome.settle_tail {
            super::tail::publish_settled(self, tail).await;
        }
    }

    /// Rolls mid-run subagent `model_nanos` into the owning durable task (if any)
    /// and cancels the entire tree (`Down::Cancel`) if `max_model_nanos` exhausted.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub(crate) async fn rollup_subagent_midrun_usage(
        &self,
        child_lane_id: &Uuid7,
        model_nanos: Nanos,
    ) -> Result<Vec<CancelTarget>> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_ROLLUP))?;
        let Some(lineage) = sqlx::query_as::<_, LaneLineage>(sql::LOAD_LANE_LINEAGE)
            .bind(child_lane_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query(CONTEXT_ROLLUP))?
        else {
            tx.commit().await.map_err(query(CONTEXT_ROLLUP))?;
            return Ok(Vec::new());
        };
        let Some(task_id) = lineage.root_durable_task_id() else {
            tx.commit().await.map_err(query(CONTEXT_ROLLUP))?;
            return Ok(Vec::new());
        };
        let targets = self
            .rollup_durable_task_nanos(&mut tx, &lineage.root_lane_id, &task_id, model_nanos)
            .await?;
        tx.commit().await.map_err(query(CONTEXT_ROLLUP))?;
        if !targets.is_empty() {
            super::kill::publish_cancels(self, &targets).await;
        }
        Ok(targets)
    }
}
