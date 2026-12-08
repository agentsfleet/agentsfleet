//! Synthetic plan data for scenarios through the ordinary lifecycle.
//! These constructors neither validate targets nor change authorization paths.

use af_core::id::Uuid7;
use af_wire::{decision::NamedQuestion, durable_task::DurableTaskLimits};

use super::{PreparedDurableTask, PreparedPlan};

impl PreparedDurableTask {
    /// Assembles already-prepared fixture data; native bind guards still apply.
    #[must_use]
    pub const fn from_parts(
        title: String,
        objective: String,
        questions: Vec<NamedQuestion>,
        goal_digest: String,
        target_json: String,
        limits: DurableTaskLimits,
    ) -> Self {
        Self {
            title,
            objective,
            questions,
            goal_digest,
            target_json,
            limits,
        }
    }
}

impl PreparedPlan {
    /// Assembles one complete fixture plan of new tasks keyed by `source_turn_id`.
    #[must_use]
    pub fn from_parts(
        source_turn_id: Uuid7,
        digest: String,
        items: Vec<PreparedDurableTask>,
    ) -> Self {
        let binding_key = source_turn_id.clone();
        Self::with_key(source_turn_id, binding_key, digest, items)
    }

    /// Assembles one fixture plan keyed by an explicit per-call `binding_key`.
    #[must_use]
    pub fn with_key(
        source_turn_id: Uuid7,
        binding_key: Uuid7,
        digest: String,
        items: Vec<PreparedDurableTask>,
    ) -> Self {
        Self {
            source_turn_id,
            binding_key,
            digest,
            items: items
                .into_iter()
                .map(|task| super::PreparedItem::New { task })
                .collect(),
        }
    }
}

impl super::DurableTasks {
    /// Makes `run` the first run of `task`'s generation, through the statement
    /// an issue attaches a continuation's run with. A suite that judges a
    /// task's goal holds a run bound to it without assigning the continuation.
    ///
    /// # Errors
    /// Datastore failures. `false` when the task cannot start another run.
    pub async fn attach_run(
        &self,
        run: &Uuid7,
        task: &Uuid7,
        generation: u64,
    ) -> crate::Result<bool> {
        use sqlx::Connection as _;

        let mut connection = self.runs.pool().acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(crate::error::query("begin fixture task attach"))?;
        sqlx::query(
            "INSERT INTO exec.lanes \
                (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status, \
                 fencing_token, active_attempt_id, last_runner_id, active_conn_id, \
                 run_expires_at, created_at, updated_at) \
             SELECT $2, l.workspace_id, l.fleet_id, l.tenant_id, l.fleet_id, $3, $4, \
                    l.fencing_token, l.id, l.runner_id, l.active_conn_id, \
                    l.run_expires_at, now(), now() \
             FROM exec.attempts l WHERE l.id = $1 \
             ON CONFLICT (id) DO UPDATE SET last_runner_id = EXCLUDED.last_runner_id, \
                active_attempt_id = EXCLUDED.active_attempt_id, \
                active_conn_id = EXCLUDED.active_conn_id, \
                status = EXCLUDED.status, \
                fencing_token = EXCLUDED.fencing_token, run_expires_at = EXCLUDED.run_expires_at, \
                ready_at = NULL, updated_at = now()",
        )
        .bind(run)
        .bind(task)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::RUNNING)
        .execute(&mut *tx)
        .await
        .map_err(crate::error::query("seed fixture task lane row"))?;
        let (fleet_id, workspace_id): (Uuid7, Uuid7) = sqlx::query_as(
            "UPDATE exec.attempts SET lane_id = $2, durable_task_id = $2 WHERE id = $1 \
             RETURNING fleet_id, workspace_id",
        )
        .bind(run)
        .bind(task)
        .fetch_one(&mut *tx)
        .await
        .map_err(crate::error::query("bind fixture run to task"))?;
        let generation = i64::try_from(generation).unwrap_or(i64::MAX);
        let deadline: Option<jiff_sqlx::Timestamp> =
            sqlx::query_scalar(include_str!("sql/issue_run.sql"))
                .bind(run)
                .bind(task)
                .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
                .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
                .bind(generation)
                .bind(self.times().slice_seconds())
                .bind(super::run::NANOS_PER_SECOND)
                .bind(&fleet_id)
                .bind(&workspace_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(crate::error::query("attach a fixture run to its task"))?;
        if deadline.is_some() {
            tx.commit()
                .await
                .map_err(crate::error::query("commit fixture task attach"))?;
            Ok(true)
        } else {
            tx.rollback()
                .await
                .map_err(crate::error::query("rollback fixture task attach"))?;
            Ok(false)
        }
    }
}
