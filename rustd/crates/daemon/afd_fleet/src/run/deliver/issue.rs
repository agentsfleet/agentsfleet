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

/// Assignment context loaded on the shared connection (best-effort branches
/// plus fail-closed `unfinished_tasks` on judged non-task runs).
pub(super) struct BestEffortContext {
    pub(super) compaction: Option<af_wire::context::ContextLoadResponse>,
    pub(super) history: Vec<af_wire::run::Turn<'static>>,
    pub(super) memory: Option<af_wire::memory::MemoryLoadResponse<'static>>,
    pub(super) task_source: Option<TaskSource>,
    pub(super) share_overlays: Vec<af_wire::subagent_verb::ShareOverlay<'static>>,
    pub(super) unfinished_tasks: Vec<DurableTaskInputCandidate>,
}

enum HistoryPlan {
    None,
    SamePool(i64),
    OffPool,
    GateAsking,
}

enum TaskSourcePlan {
    None,
    Fresh,
    Resumed,
}

struct ContextPlan {
    scope: Option<String>,
    expected_identity: Option<af_context::Identity>,
    history: HistoryPlan,
    same_memory_pool: bool,
    task_source: TaskSourcePlan,
    include_unfinished_tasks: bool,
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
        let (checkpoint_turn_id, turn_resume) = self
            .load_turn_resume(&mut conn, runner, checked, &issued)
            .await?;
        let finished_calls = self
            .load_finished_calls(&mut conn, checked, &issued.run_id)
            .await?;
        let has_turn_resume = turn_resume.is_some();
        let BestEffortContext {
            compaction,
            mut history,
            mut memory,
            task_source,
            share_overlays,
            unfinished_tasks,
        } = self
            .load_best_effort_context(&mut conn, checked, &issued, has_turn_resume, policy)
            .await?;
        let pending_uploads =
            super::uploads::load_for_assignment(&mut conn, checked, has_turn_resume, &mut history)
                .await;
        // Release the single database connection before any cross-pool memory read
        // or external R2 signing I/O (`RULE CNX`).
        drop(conn);
        if !self.memories.uses_pool(self.runs.pool()) {
            memory = self.load_window_off_pool(&checked.acquired).await;
        }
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

    fn plan_best_effort_context(
        &self,
        checked: &CheckedFleetWork,
        issued: &Issued,
        has_turn_resume: bool,
        policy: &ExecutionPolicy<'_>,
    ) -> ContextPlan {
        let acquired = &checked.acquired;
        let include_compaction = super::compaction::should_load_chat_compaction(
            issued,
            checked.event_type,
            has_turn_resume,
        );
        let scope =
            include_compaction.then(|| afd_turns::context::fleet_identity(&acquired.fleet_id));
        let expected_identity = scope.as_deref().and_then(|s| {
            super::compaction::chat_compaction_identity(s, &checked.installed.name, policy)
        });
        let history = if history::is_ordinary_history(acquired, checked.event_type) {
            self.thread
                .page_turns_for_pool(self.runs.pool())
                .map_or(HistoryPlan::OffPool, HistoryPlan::SamePool)
        } else if history::is_gate_asking_history(acquired, checked.event_type, has_turn_resume) {
            HistoryPlan::GateAsking
        } else {
            HistoryPlan::None
        };
        let task_source = if issued.decision.is_none() || issued.task.is_some() {
            TaskSourcePlan::None
        } else if acquired.opened.origin.resumes_turn_id.is_some() {
            TaskSourcePlan::Resumed
        } else {
            TaskSourcePlan::Fresh
        };
        let include_unfinished_tasks =
            issued.decision.is_some() && issued.task.is_none() && acquired.opened.judged;
        ContextPlan {
            scope,
            expected_identity,
            history,
            same_memory_pool: self.memories.uses_pool(self.runs.pool()),
            task_source,
            include_unfinished_tasks,
        }
    }

    pub(super) async fn load_best_effort_context(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
        has_turn_resume: bool,
        policy: &ExecutionPolicy<'_>,
    ) -> Result<BestEffortContext> {
        let acquired = &checked.acquired;
        let plan = self.plan_best_effort_context(checked, issued, has_turn_resume, policy);
        let connection = match conn.get().await {
            Ok(connection) => connection,
            Err(failure) => {
                if plan.include_unfinished_tasks {
                    return Err(failure);
                }
                return Ok(self
                    .degrade_best_effort_on_acquire_error(acquired, &failure, &plan)
                    .await);
            }
        };

        let params = folded_context_params(acquired, &plan);
        let rows = match super::context::fetch_on(connection, &params).await {
            Ok(rows) => rows,
            Err(_failed) => {
                // Release before fallback: with `test_before_acquire(false)`, a
                // backend closed while idle fails this first statement; dropping
                // the `PoolConnection` lets sqlx discard it and dial fresh.
                conn.release();
                return self
                    .load_best_effort_fallback(conn, checked, issued, has_turn_resume, policy)
                    .await;
            }
        };
        let folded = super::context::decode_rows(rows)?;
        let (compaction, after_sequence) = plan.scope.map_or((None, None), |scope| {
            super::compaction::decode_chat_compaction(
                scope,
                plan.expected_identity.as_ref(),
                folded.compaction_document,
            )
        });
        let memory = plan.same_memory_pool.then(|| {
            afd_memory::Memories::assemble_window(
                &acquired.fleet_id,
                acquired.opened.memory,
                folded.memory_entries,
            )
        });
        let task_source = match plan.task_source {
            TaskSourcePlan::None => None,
            TaskSourcePlan::Fresh => fresh_task_source(acquired),
            TaskSourcePlan::Resumed => folded.origin_turn.and_then(|o| o.task_source()),
        };
        let share_overlays = crate::subagent::decode_share_overlays(&folded.share_overlays);
        let history = match plan.history {
            HistoryPlan::SamePool(page_turns) => {
                assemble_same_pool_history(
                    connection,
                    acquired,
                    page_turns,
                    after_sequence,
                    folded.compaction_watermark,
                    folded.history_turns,
                    folded.history_calls,
                )
                .await
            }
            HistoryPlan::OffPool => {
                conn.release();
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
                    after_sequence,
                )
                .await
            }
            HistoryPlan::GateAsking => self.gate_asking_history_on(conn, acquired).await,
            HistoryPlan::None => Vec::new(),
        };

        Ok(BestEffortContext {
            compaction,
            history,
            memory,
            task_source,
            share_overlays,
            unfinished_tasks: folded.unfinished_tasks,
        })
    }

    async fn degrade_best_effort_on_acquire_error(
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
        }
    }

    /// Runs each loader individually on `conn` when the folded query failed on a
    /// live connection: fail-closed `unfinished_tasks` propagates any `fleet.tasks`
    /// error immediately while each best-effort component isolates only its own
    /// fault and emits its exact warning event.
    async fn load_best_effort_fallback(
        &self,
        conn: &mut super::ContextConn<'_>,
        checked: &CheckedFleetWork,
        issued: &Issued,
        has_turn_resume: bool,
        policy: &ExecutionPolicy<'_>,
    ) -> Result<BestEffortContext> {
        let unfinished_tasks = self.unfinished_tasks(conn, checked, issued).await?;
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

fn folded_context_params<'a>(
    acquired: &'a Acquired,
    plan: &'a ContextPlan,
) -> super::context::FoldedContextParams<'a> {
    super::context::FoldedContextParams {
        workspace_id: &acquired.workspace_id,
        fleet_id: &acquired.fleet_id,
        lane_id: &acquired.lane_id,
        turn_id: &acquired.turn_id,
        cursor_created_at: acquired.turn_created_at,
        compaction: if plan.scope.is_some() {
            super::context::CompactionQuery::Load(plan.expected_identity.as_ref())
        } else {
            super::context::CompactionQuery::Skip
        },
        history_page_turns: match plan.history {
            HistoryPlan::SamePool(page_turns) => Some(page_turns),
            HistoryPlan::None | HistoryPlan::OffPool | HistoryPlan::GateAsking => None,
        },
        memory_reads_workspace: plan.same_memory_pool.then_some(acquired.opened.memory.read),
        include_origin: matches!(plan.task_source, TaskSourcePlan::Resumed),
        include_unfinished_tasks: plan.include_unfinished_tasks,
    }
}

async fn assemble_same_pool_history(
    connection: &mut sqlx::PgConnection,
    acquired: &Acquired,
    page_turns: i64,
    after_sequence: Option<i64>,
    compaction_watermark: Option<i64>,
    history_turns: Vec<history::FinishedTurn>,
    history_calls: Vec<history::CallRow>,
) -> Vec<af_wire::run::Turn<'static>> {
    if compaction_watermark == after_sequence {
        return history::complete_history_page_on(
            connection,
            acquired,
            after_sequence,
            page_turns,
            history_turns,
            history_calls,
        )
        .await;
    }
    let at = afd_turns::view::Cursor {
        created_at: acquired.turn_created_at,
        turn_id: acquired.turn_id.clone(),
    };
    history::turns_before_with_connection(
        connection,
        &acquired.workspace_id,
        &acquired.fleet_id,
        &at,
        after_sequence,
        page_turns,
    )
    .await
}

fn fresh_task_source(acquired: &Acquired) -> Option<TaskSource> {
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
