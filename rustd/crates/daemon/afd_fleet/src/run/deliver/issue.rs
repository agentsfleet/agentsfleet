//! Freeze the durable assignment target and serialize while the policy still borrows its inputs.

use std::time::Instant;

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_wire::{
    durable_task::DurableTaskInputCandidate,
    policy::ExecutionPolicy,
    run::{RunPayload, TaskSource},
};
use jiff::Timestamp;

use crate::Result;
use crate::run::{
    AssignedRun, Billed, Issued, Target,
    answer::{Context, payload},
    envelope::Acquired,
    history,
    pull::{Assigned, CheckedFleetWork, RunService, Step, assignment_lost},
};

/// The default task source could not be read; the run issues without one.
const EVENT_TASK_SOURCE_UNREAD: &str = "run_task_source_read_failed";

/// Policy and non-secret workspace capability metadata ready to hand to `issue_ready`.
pub(super) struct PreparedPolicy<'a> {
    pub(super) policy: ExecutionPolicy<'a>,
    pub(super) capabilities: Option<af_wire::run::WorkspaceCapabilities<'static>>,
}

impl RunService {
    pub(super) async fn issue_ready<T, F>(
        &self,
        runner: &Uuid7,
        checked: &CheckedFleetWork,
        prepared: PreparedPolicy<'_>,
        now: Timestamp,
        began: Instant,
        emit: &mut F,
    ) -> Result<Step<Assigned<T>>>
    where
        T: Send,
        F: for<'a> FnMut(RunPayload<'a>, AssignedRun) -> T + Send,
    {
        let billed = Billed {
            tenant_id: &checked.billed.tenant_id,
            posture: checked.billed.posture.as_str(),
            provider: &checked.billed.provider,
            model: &checked.billed.model,
        };
        let issued = match self
            .runs
            .issue_with_id(
                runner,
                &checked.acquired,
                billed,
                checked.attempt_id.clone(),
                now,
            )
            .await?
        {
            Ok(issued) => issued,
            Err(refused) => return Ok(assignment_lost(runner, &checked.acquired, refused)),
        };
        if checked.acquired.kind == crate::run::Kind::Reassigned {
            self.runs
                .publish_restarted(&checked.acquired, &issued)
                .await;
        }
        af_observability::producers::fleet::runner::run_taken(runner.as_str());
        let issued_at = super::queue_wait::issued_at(now, began);
        super::log_issued(runner, &issued.run_id, &checked.acquired, issued_at);
        Box::pin(self.render_assignment(runner, checked, prepared, issued, emit)).await
    }

    async fn render_assignment<T, F>(
        &self,
        runner: &Uuid7,
        checked: &CheckedFleetWork,
        prepared: PreparedPolicy<'_>,
        issued: Issued,
        emit: &mut F,
    ) -> Result<Step<Assigned<T>>>
    where
        T: Send,
        F: for<'a> FnMut(RunPayload<'a>, AssignedRun) -> T + Send,
    {
        let PreparedPolicy {
            mut policy,
            capabilities: workspace_capabilities,
        } = prepared;
        withhold_task_tools(&mut policy.tools, issued.decision.is_some());
        let run_id = issued.run_id.clone();
        let metadata = metadata(&issued, checked);
        let context = self
            .load_assignment_context(runner, checked, &policy, issued, workspace_capabilities)
            .await?;
        let body = history::fit_frame(payload(
            &run_id,
            &checked.acquired,
            checked.event_type,
            &checked.installed,
            policy,
            context,
        ));
        Ok(Step::Go(Assigned(emit(body, metadata))))
    }

    async fn load_assignment_context(
        &self,
        runner: &Uuid7,
        checked: &CheckedFleetWork,
        policy: &ExecutionPolicy<'_>,
        issued: Issued,
        workspace_capabilities: Option<af_wire::run::WorkspaceCapabilities<'static>>,
    ) -> Result<Context<'static>> {
        let mut conn = super::ContextConn::new(self.runs.pool());
        let unfinished_tasks = self.unfinished_tasks(&mut conn, checked, &issued).await?;
        let (checkpoint_turn_id, turn_resume) = self
            .load_turn_resume(&mut conn, runner, checked, &issued)
            .await?;
        let finished_calls = self
            .load_finished_calls(&mut conn, checked, &issued.run_id)
            .await?;
        let (compaction, after_sequence) = self
            .load_optional_chat_compaction(
                &mut conn,
                checked,
                &issued,
                turn_resume.is_some(),
                policy,
            )
            .await;
        let mut history = self
            .assignment_history_on(&mut conn, checked, turn_resume.is_some(), after_sequence)
            .await;
        let pending_uploads = super::uploads::load_for_assignment(
            &mut conn,
            checked,
            turn_resume.is_some(),
            &mut history,
        )
        .await;
        let memory = self.window_for(&mut conn, &checked.acquired).await;
        let task_source = self.task_source(&mut conn, checked, &issued).await;
        let share_overlays = self
            .load_share_overlays(&mut conn, &checked.acquired.lane_id)
            .await;
        // Release the single database connection before any external R2 signing I/O.
        drop(conn);
        let uploads = super::uploads::sign_for_assignment(
            self.turn_checkpoints.upload_storage(),
            checked,
            pending_uploads,
            &mut history,
            self.runs.limits().turn_checkpoints.transfer_window,
        )
        .await;
        Ok(Context {
            history,
            memory,
            compaction,
            decision: issued.decision,
            task: issued.task,
            task_source,
            turn_resume,
            checkpoint_turn_id,
            finished_calls,
            expires_at: issued.expires_at,
            unfinished_tasks,
            resume_from_checkpoint: self.runs.checkpoint_resume_enabled(),
            subagent: crate::subagent::context_for_acquired(&checked.acquired),
            share_overlays,
            workspace_capabilities,
            uploads,
        })
    }

    async fn load_finished_calls(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        run_id: &Uuid7,
    ) -> Result<Vec<af_wire::run::EarlierCall<'static>>> {
        if checked.acquired.earlier_runs == 0 {
            return Ok(Vec::new());
        }
        crate::run::Runs::finished_calls_on(
            conn.get().await?,
            &checked.acquired.fleet_id,
            &checked.acquired.turn_id,
            run_id,
        )
        .await
    }

    async fn load_optional_chat_compaction(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
        has_turn_resume: bool,
        policy: &ExecutionPolicy<'_>,
    ) -> (Option<af_wire::context::ContextLoadResponse>, Option<i64>) {
        if issued.task.is_none()
            && checked.event_type == af_wire::turn::TurnKind::Chat
            && !has_turn_resume
        {
            self.load_chat_compaction(conn, checked, policy).await
        } else {
            (None, None)
        }
    }

    async fn load_share_overlays(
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

    async fn load_turn_resume(
        &self,
        conn: &mut super::ContextConn<'_>,
        runner: &Uuid7,
        checked: &CheckedFleetWork,
        issued: &Issued,
    ) -> Result<(Option<String>, Option<af_wire::run::TurnResume>)> {
        if !(issued.task.is_none()
            && self.runs.checkpoint_resume_enabled()
            && checked.acquired.opened.may_resume_checkpoint)
        {
            return Ok((None, None));
        }
        let run = super::super::turn_checkpoint::TurnRun {
            runner_id: runner,
            run_id: &issued.run_id,
            fencing_token: checked.acquired.fence.as_u64(),
        };
        let mut guarded =
            super::super::turn_checkpoint::transaction::guard(conn.take_or_acquire().await?);
        let (owner, descriptor, retire_workspace) = self
            .turn_checkpoints
            .resume_with_owner_on(&self.runs, &mut guarded, run)
            .await?;
        conn.put(super::super::turn_checkpoint::transaction::into_inner(
            guarded,
        ));
        if let Some(workspace) = retire_workspace {
            conn.release();
            self.turn_checkpoints.retire_workspace(&workspace).await?;
        }
        let root = (owner != checked.acquired.turn_id).then(|| owner.as_str().to_owned());
        Ok((root, descriptor))
    }

    /// Reads unfinished tasks for a judged non-task run.
    async fn unfinished_tasks(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
    ) -> Result<Vec<DurableTaskInputCandidate>> {
        if !(issued.decision.is_some() && issued.task.is_none() && checked.acquired.opened.judged) {
            return Ok(Vec::new());
        }
        let acq = &checked.acquired;
        crate::durable_task::inputs::unfinished(conn.get().await?, &acq.fleet_id, &acq.workspace_id)
            .await
    }

    /// Best-effort default `task_source` for `task_start`.
    async fn task_source(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
    ) -> Option<TaskSource> {
        if issued.decision.is_none() || issued.task.is_some() {
            return None;
        }
        let acquired = &checked.acquired;
        self.origin_task_source(conn, acquired)
            .await
            .unwrap_or_else(|failure| {
                let Logged { error_code, reason } = failure.logged();
                let (event, fleet_id, message) = (
                    EVENT_TASK_SOURCE_UNREAD,
                    acquired.fleet_id.as_str(),
                    format_args!("the run issues without a default task source; the read failed"),
                );
                tracing::warn!(message, event, error_code, fleet_id, reason);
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

fn metadata(issued: &Issued, checked: &CheckedFleetWork) -> AssignedRun {
    let acquired = &checked.acquired;
    AssignedRun {
        run_id: issued.run_id.clone(),
        expires_at: issued.expires_at,
        target: Some(Target::issued(acquired, issued.created_at)),
        // Columns `select_run_for_report.sql` reads; durable tasks renew on their own path.
        reported: issued.task.is_none().then(|| crate::run::Reported {
            lane_id: acquired.lane_id.clone(),
            lane_type: acquired.lane_type.clone(),
            parent_lane_id: acquired.parent_lane_id.clone(),
            fleet_id: acquired.fleet_id.clone(),
            workspace_id: acquired.workspace_id.clone(),
            tenant_id: checked.billed.tenant_id.clone(),
            turn_id: acquired.turn_id.clone(),
            actor: acquired.actor.clone(),
            posture: checked.billed.posture.as_str().to_owned(),
            provider: checked.billed.provider.to_string(),
            model: checked.billed.model.to_string(),
            fence: acquired.fence,
            run_created_at: issued.created_at,
            turn_created_at: acquired.turn_created_at,
            durable_task: false,
            catalogue_version: Some(acquired.opened.catalogue_version),
        }),
    }
}

fn withhold_task_tools(tools: &mut Vec<std::borrow::Cow<'_, str>>, judged: bool) {
    if !judged {
        tools.retain(|tool| !crate::policy::catalog::TASK_TOOLS.contains(&tool.as_ref()));
    }
}

#[cfg(test)]
#[path = "issue_tests.rs"]
mod tests;
