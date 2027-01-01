//! Acquire-error degradation and per-branch fallbacks for best-effort assignment context.

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_wire::{durable_task::DurableTaskInputCandidate, policy::ExecutionPolicy, run::TaskSource};

use super::best_effort::{BestEffortContext, ContextPlan, HistoryPlan, TaskSourcePlan};
use crate::Result;
use crate::run::{
    Issued,
    envelope::Acquired,
    history,
    pull::{CheckedFleetWork, RunService},
};

/// The default task source could not be read; the run issues without one.
const EVENT_TASK_SOURCE_UNREAD: &str = "run_task_source_read_failed";

impl RunService {
    pub(super) async fn degrade_best_effort_on_acquire_error(
        &self,
        acquired: &Acquired,
        failure: &crate::Error,
        plan: &ContextPlan,
    ) -> BestEffortContext {
        // Pool acquisition failed once: degrade cleanly without retrying 5 acquires.
        if matches!(
            plan.history,
            HistoryPlan::SamePool(_) | HistoryPlan::GateAsking
        ) {
            history::history_unavailable(failure, &acquired.fleet_id, &acquired.turn_id);
        }
        if plan.same_memory_pool {
            super::window::log_window_read_failed(&acquired.fleet_id, failure);
        }
        let task_source = match plan.task_source {
            TaskSourcePlan::None => None,
            TaskSourcePlan::Fresh => fresh_task_source(acquired),
            TaskSourcePlan::Resumed => {
                log_task_source_unread(&acquired.fleet_id, failure);
                None
            }
        };
        let history = if matches!(plan.history, HistoryPlan::OffPool) {
            let at = afd_turns::view::Cursor {
                created_at: acquired.turn_created_at,
                turn_id: acquired.turn_id.clone(),
            };
            history::turns_before(
                self.thread.as_ref(),
                &acquired.workspace_id,
                &acquired.fleet_id,
                &at,
                true,
                None,
            )
            .await
        } else {
            Vec::new()
        };
        BestEffortContext {
            compaction: None,
            history,
            memory: None,
            task_source,
            share_overlays: Vec::new(),
            unfinished_tasks: Vec::new(),
            completed_tasks: Vec::new(),
        }
    }

    /// Runs each loader individually on `conn` when the folded query failed on a
    /// live connection: fail-closed `unfinished_tasks` propagates any `fleet.tasks`
    /// error immediately while each best-effort component isolates only its own
    /// fault and emits its exact warning event.
    pub(super) async fn load_best_effort_fallback(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
        has_turn_resume: bool,
        policy: &ExecutionPolicy<'_>,
    ) -> Result<BestEffortContext> {
        let (unfinished_tasks, completed_tasks) =
            self.task_summaries(conn, checked, issued).await?;
        let (compaction, after_sequence) = self
            .load_optional_chat_compaction(conn, checked, issued, has_turn_resume, policy)
            .await;
        let history = self
            .assignment_history_on(conn, checked, has_turn_resume, after_sequence)
            .await;
        let memory = if self.memories.uses_pool(self.runs.pool()) {
            self.window_for(conn, &checked.acquired).await
        } else {
            None
        };
        let task_source = self.task_source(conn, checked, issued).await;
        let share_overlays = self
            .load_share_overlays(conn, &checked.acquired.lane_id)
            .await;
        Ok(BestEffortContext {
            compaction,
            history,
            memory,
            task_source,
            share_overlays,
            unfinished_tasks,
            completed_tasks,
        })
    }

    pub(super) async fn load_share_overlays(
        &self,
        conn: &mut super::ContextConn<'_>,
        lane_id: &Uuid7,
    ) -> Vec<af_wire::subagent_verb::ShareOverlay<'static>> {
        let Ok(connection) = conn.get().await else {
            return Vec::new();
        };
        crate::run::Runs::load_share_overlays_on(connection, lane_id)
            .await
            .unwrap_or_default()
    }

    /// Reads unfinished tasks (fail-closed) and completed tasks with readable
    /// checkpoints (best-effort) for a judged non-task run.
    async fn task_summaries(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
    ) -> Result<(
        Vec<DurableTaskInputCandidate>,
        Vec<af_wire::durable_task::CompletedDurableTaskSummary>,
    )> {
        if !(issued.decision.is_some() && issued.task.is_none() && checked.acquired.opened.judged) {
            return Ok((Vec::new(), Vec::new()));
        }
        let connection = conn.get().await?;
        let acq = &checked.acquired;
        let unfinished =
            crate::durable_task::inputs::unfinished(connection, &acq.fleet_id, &acq.workspace_id)
                .await?;
        let completed = crate::durable_task::inputs::completed_with_checkpoints(
            connection,
            &acq.fleet_id,
            &acq.workspace_id,
        )
        .await
        .unwrap_or_default();
        Ok((unfinished, completed))
    }

    /// Best-effort default `task_source` for `task_start`.
    pub(super) async fn task_source(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
    ) -> Option<TaskSource> {
        if issued.decision.is_none() || issued.task.is_some() {
            return None;
        }
        let acquired = &checked.acquired;
        if acquired.opened.origin.resumes_turn_id.is_none() {
            return fresh_task_source(acquired);
        }
        self.origin_task_source(conn, acquired)
            .await
            .unwrap_or_else(|failure| {
                log_task_source_unread(&acquired.fleet_id, &failure);
                None
            })
    }

    async fn origin_task_source(
        &self,
        conn: &mut super::ContextConn<'_>,
        acquired: &Acquired,
    ) -> Result<Option<TaskSource>> {
        let origin = crate::run::origin::load(
            conn.get().await?,
            &acquired.turn_id,
            &acquired.fleet_id,
            &acquired.workspace_id,
        )
        .await?;
        Ok(origin.and_then(|o| o.task_source()))
    }
}

pub(super) fn fresh_task_source(acquired: &Acquired) -> Option<TaskSource> {
    let producer = acquired.opened.origin.producer.as_deref()?;
    crate::durable_task::accept::source::human_task_source(
        &acquired.turn_id,
        &acquired.actor,
        producer,
        acquired.opened.origin.slack_person_allowed,
        &acquired.request_json,
    )
}

fn log_task_source_unread(fleet_id: &Uuid7, failure: &crate::Error) {
    let Logged { error_code, reason } = failure.logged();
    let (event, fleet_id, message) = (
        EVENT_TASK_SOURCE_UNREAD,
        fleet_id.as_str(),
        format_args!("the run issues without a default task source; the read failed"),
    );
    tracing::warn!(message, event, error_code, fleet_id, reason);
}
