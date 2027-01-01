//! Folded best-effort assignment context planning and assembly.

use af_wire::{
    durable_task::{CompletedDurableTaskSummary, DurableTaskInputCandidate},
    policy::ExecutionPolicy,
    run::TaskSource,
};

use crate::Result;
use crate::run::{
    Issued,
    envelope::Acquired,
    history,
    pull::{CheckedFleetWork, RunService},
};

/// Assignment context loaded on the shared connection (best-effort branches
/// plus fail-closed `unfinished_tasks` on judged non-task runs).
pub(super) struct BestEffortContext {
    pub(super) compaction: Option<af_wire::context::ContextLoadResponse>,
    pub(super) history: Vec<af_wire::run::Turn<'static>>,
    pub(super) memory: Option<af_wire::memory::MemoryLoadResponse<'static>>,
    pub(super) task_source: Option<TaskSource>,
    pub(super) share_overlays: Vec<af_wire::subagent_verb::ShareOverlay<'static>>,
    pub(super) unfinished_tasks: Vec<DurableTaskInputCandidate>,
    pub(super) completed_tasks: Vec<CompletedDurableTaskSummary>,
}

pub(super) enum HistoryPlan {
    None,
    SamePool(i64),
    OffPool,
    GateAsking,
}

pub(super) enum TaskSourcePlan {
    None,
    Fresh,
    Resumed,
}

pub(super) struct ContextPlan {
    scope: Option<String>,
    expected_identity: Option<af_context::Identity>,
    pub(super) history: HistoryPlan,
    pub(super) same_memory_pool: bool,
    pub(super) task_source: TaskSourcePlan,
    include_unfinished_tasks: bool,
}

struct FoldedHistory {
    compaction_watermark: Option<i64>,
    turns: Vec<history::FinishedTurn>,
    calls: Vec<history::CallRow>,
}

impl RunService {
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
        Ok(self
            .assemble_folded_context(conn, acquired, plan, folded)
            .await)
    }

    async fn assemble_folded_context(
        &self,
        conn: &mut super::ContextConn<'_>,
        acquired: &Acquired,
        plan: ContextPlan,
        folded: super::context::FoldedContext,
    ) -> BestEffortContext {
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
            TaskSourcePlan::Fresh => super::best_effort_fallback::fresh_task_source(acquired),
            TaskSourcePlan::Resumed => folded.origin_turn.and_then(|o| o.task_source()),
        };
        let share_overlays = crate::subagent::decode_share_overlays(&folded.share_overlays);
        let history = self
            .resolve_folded_history(
                conn,
                acquired,
                plan.history,
                after_sequence,
                FoldedHistory {
                    compaction_watermark: folded.compaction_watermark,
                    turns: folded.history_turns,
                    calls: folded.history_calls,
                },
            )
            .await;

        BestEffortContext {
            compaction,
            history,
            memory,
            task_source,
            share_overlays,
            unfinished_tasks: folded.unfinished_tasks,
            completed_tasks: folded.completed_tasks,
        }
    }

    async fn resolve_folded_history(
        &self,
        conn: &mut super::ContextConn<'_>,
        acquired: &Acquired,
        plan: HistoryPlan,
        after_sequence: Option<i64>,
        folded: FoldedHistory,
    ) -> Vec<af_wire::run::Turn<'static>> {
        match plan {
            HistoryPlan::SamePool(page_turns) => match conn.get().await {
                Ok(connection) => {
                    assemble_same_pool_history(
                        connection,
                        acquired,
                        page_turns,
                        after_sequence,
                        folded,
                    )
                    .await
                }
                Err(failure) => {
                    history::history_unavailable(&failure, &acquired.fleet_id, &acquired.turn_id);
                    Vec::new()
                }
            },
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
        }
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
    folded: FoldedHistory,
) -> Vec<af_wire::run::Turn<'static>> {
    if folded.compaction_watermark == after_sequence {
        return history::complete_history_page_on(
            connection,
            acquired,
            after_sequence,
            page_turns,
            folded.turns,
            folded.calls,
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
