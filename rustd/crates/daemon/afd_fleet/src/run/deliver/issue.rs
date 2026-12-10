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

use crate::{
    Result,
    run::{
        AssignedRun, Billed, Issued, Target,
        answer::{Context, payload},
        envelope::Acquired,
        history,
        pull::{Assigned, CheckedFleetWork, RunService, Step, assignment_lost},
    },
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
        let issued = match self
            .runs
            .issue_with_id(
                runner,
                &checked.acquired,
                Billed {
                    tenant_id: &checked.billed.tenant_id,
                    posture: checked.billed.posture.as_str(),
                    provider: &checked.billed.provider,
                    model: &checked.billed.model,
                },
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
        super::log_issued(
            runner,
            &issued.run_id,
            &checked.acquired,
            super::queue_wait::issued_at(now, began),
        );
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
        let unfinished_tasks = self.unfinished_tasks(checked, &issued).await?;
        let turn_resume = if issued.task.is_none()
            && self.runs.checkpoint_resume_enabled()
            && checked.acquired.opened.may_resume_checkpoint
        {
            let run = super::super::turn_checkpoint::TurnRun {
                runner_id: runner,
                run_id: &issued.run_id,
                fencing_token: checked.acquired.fence.as_u64(),
            };
            self.turn_checkpoints.resume(&self.runs, run).await?
        } else {
            None
        };
        let finished_calls = if checked.acquired.earlier_runs > 0 {
            self.runs
                .finished_calls(
                    &checked.acquired.fleet_id,
                    &checked.acquired.turn_id,
                    &issued.run_id,
                )
                .await?
        } else {
            Vec::new()
        };
        let (compaction, after_sequence) = if issued.task.is_none()
            && checked.event_type == af_wire::turn::TurnKind::Chat
            && turn_resume.is_none()
        {
            self.load_chat_compaction(checked, &policy).await
        } else {
            (None, None)
        };
        let history = self
            .assignment_history(checked, turn_resume.is_some(), after_sequence)
            .await;
        let memory = self.window_for(&checked.acquired).await;
        let task_source = self.task_source(checked, &issued).await;
        let subagent = crate::subagent::context_for_acquired(&checked.acquired);
        let share_overlays = self
            .runs
            .load_share_overlays(&checked.acquired.lane_id)
            .await
            .unwrap_or_default();
        let metadata = metadata(&issued, checked);
        let body = history::fit_frame(payload(
            &issued.run_id,
            &checked.acquired,
            checked.event_type,
            &checked.installed,
            policy,
            Context {
                history,
                memory,
                compaction,
                decision: issued.decision,
                task: issued.task,
                task_source,
                turn_resume,
                finished_calls,
                expires_at: issued.expires_at,
                unfinished_tasks,
                resume_from_checkpoint: self.runs.checkpoint_resume_enabled(),
                subagent,
                share_overlays,
                workspace_capabilities,
            },
        ));
        Ok(Step::Go(Assigned(emit(body, metadata))))
    }

    /// The fleet's unfinished tasks, which a person's message may steer: read
    /// only for a judged run that holds no task, so any other run skips it.
    async fn unfinished_tasks(
        &self,
        checked: &CheckedFleetWork,
        issued: &Issued,
    ) -> Result<Vec<DurableTaskInputCandidate>> {
        if issued.decision.is_some() && issued.task.is_none() && checked.acquired.opened.judged {
            let mut connection = self.runs.pool().acquire().await?;
            crate::durable_task::inputs::unfinished(
                &mut connection,
                &checked.acquired.fleet_id,
                &checked.acquired.workspace_id,
            )
            .await
        } else {
            Ok(Vec::new())
        }
    }

    /// Default `task_source` for `task_start`; best-effort so a read failure
    /// still lets the run issue without a default.
    async fn task_source(&self, checked: &CheckedFleetWork, issued: &Issued) -> Option<TaskSource> {
        if issued.decision.is_none() || issued.task.is_some() {
            return None;
        }
        let acquired = &checked.acquired;
        self.origin_task_source(acquired)
            .await
            .unwrap_or_else(|failure| {
                let Logged { error_code, reason } = failure.logged();
                tracing::warn!(
                    event = EVENT_TASK_SOURCE_UNREAD,
                    error_code,
                    fleet_id = acquired.fleet_id.as_str(),
                    reason,
                    "the run issues without a default task source; the read failed"
                );
                None
            })
    }

    /// The fleet chat's saved compaction summary and, when its identity matches
    /// this run's model, window and fixed prompt, the turn sequence watermark
    /// past which history must be read. Best-effort: a read failure returns
    /// `(None, None)` so the run carries full history and falls back to RPC.
    async fn load_chat_compaction(
        &self,
        checked: &CheckedFleetWork,
        policy: &ExecutionPolicy<'_>,
    ) -> (Option<af_wire::context::ContextLoadResponse>, Option<i64>) {
        let fleet = &checked.acquired.fleet_id;
        let Ok(mut connection) = self.runs.pool().acquire().await else {
            return (None, None);
        };
        let Ok(checkpoint) = afd_turns::context::Repository::new(&mut connection, fleet.clone())
            .load()
            .await
        else {
            return (None, None);
        };
        let scope = afd_turns::context::fleet_identity(fleet);
        let after_sequence = checkpoint
            .as_ref()
            .filter(|saved| {
                chat_compaction_identity(&scope, &checked.installed.name, policy)
                    .is_some_and(|identity| saved.belongs_to(&identity))
            })
            .and_then(|saved| i64::try_from(saved.covered_through).ok());
        let resource_version = checkpoint.as_ref().map_or(0, |saved| saved.generation);
        let document = checkpoint
            .as_ref()
            .and_then(|saved| serde_json::to_value(saved).ok());
        let response = af_wire::context::ContextLoadResponse {
            scope,
            resource_version,
            checkpoint: document,
        };
        (Some(response), after_sequence)
    }

    /// The task source of the turn that opened `acquired`'s chain, if it has one.
    async fn origin_task_source(&self, acquired: &Acquired) -> Result<Option<TaskSource>> {
        let mut connection = self.runs.pool().acquire().await?;
        Ok(crate::run::origin::load(
            &mut connection,
            &acquired.turn_id,
            &acquired.fleet_id,
            &acquired.workspace_id,
        )
        .await?
        .and_then(|origin| origin.task_source()))
    }
}

/// The `af_context::Identity` the runner computes for a fresh fleet chat run.
fn chat_compaction_identity(
    scope: &str,
    fleet_name: &str,
    policy: &ExecutionPolicy<'_>,
) -> Option<af_context::Identity> {
    let measured = serde_json::to_vec(&(
        af_wire::context::CHAT_ESTIMATOR,
        policy.context.model.as_ref(),
        policy.inference.as_ref(),
        policy.model_context_tokens,
    ))
    .ok()?;
    let fixed = af_wire::context::fixed_chat_prompt(fleet_name);
    Some(af_context::Identity {
        scope: scope.to_owned(),
        model: af_core::etag::sha256_hex(&measured),
        pinned: af_core::etag::sha256_hex(fixed.as_bytes()),
    })
}

fn metadata(issued: &Issued, checked: &CheckedFleetWork) -> AssignedRun {
    let acquired = &checked.acquired;
    AssignedRun {
        run_id: issued.run_id.clone(),
        expires_at: issued.expires_at,
        target: Some(Target {
            fleet_id: acquired.fleet_id.clone(),
            turn_id: acquired.turn_id.clone(),
            run_created_at: issued.created_at,
            turn_created_at: acquired.turn_created_at,
            timing_eligible: true,
            fence: acquired.fence.as_i64(),
        }),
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

/// The task tools need a judge: a run that carries no decision profile — its
/// host is not task-capable, or the profile went between the assignment and
/// the issue — is offered none.
fn withhold_task_tools(tools: &mut Vec<std::borrow::Cow<'_, str>>, judged: bool) {
    if !judged {
        tools.retain(|tool| !afd_gate::policy::catalog::TASK_TOOLS.contains(&tool.as_ref()));
    }
}

#[cfg(test)]
mod tests {
    use afd_gate::policy::catalog::{TASK_TOOLS, offered};

    use super::withhold_task_tools;

    fn task_tools(tools: &[std::borrow::Cow<'_, str>]) -> usize {
        tools
            .iter()
            .filter(|tool| TASK_TOOLS.contains(&tool.as_ref()))
            .count()
    }

    // Withhold task tools when no judge profile is present.
    #[test]
    fn a_run_without_a_decision_profile_is_offered_no_task_tools() {
        let mut incapable = offered(false);
        let mut unprofiled = offered(true);
        let mut judged = offered(true);

        withhold_task_tools(&mut incapable, false);
        withhold_task_tools(&mut unprofiled, false);
        withhold_task_tools(&mut judged, true);

        assert_eq!(task_tools(&incapable), 0);
        assert_eq!(task_tools(&unprofiled), 0);
        assert_eq!(task_tools(&judged), TASK_TOOLS.len());
        assert_eq!(unprofiled.len(), incapable.len(), "only the task tools go");
    }
}
