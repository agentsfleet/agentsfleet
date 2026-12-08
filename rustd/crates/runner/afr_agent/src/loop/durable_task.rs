//! What a durable task adds to its root loop, and the steps it adds.
//!
//! Only the root assesses boundary completions and slice yields; children
//! cannot settle goals. Per-step `after_group` keeps input incorporation,
//! effect reconciliation, and cumulative `model_nanos` checks active while
//! deferring decision-model calls to answers, slice yields, and publication
//! boundaries.

use af_wire::decision::GoalNext;
use af_wire::durable_task::DurableTaskDisposition;
use guffbolt::{Budget, Message, Step};

use super::durable_task_evidence::Unassessed;
pub(super) use super::durable_task_inputs::{changed_head, reply};
use super::durable_task_inputs::last_assistant_answer;
use super::{Ending, Harness};
use crate::decision::goal::Judged;

/// What becomes of a task's answer, a failure being the provider's.
type Answer = guffbolt::Answer<af_providers::Error>;

/// What the model is told when its goal assessment says to go on.
const CONTINUE: &str = "The accepted task goal remains incomplete. Continue the next bounded action group using the current evidence.";
/// What the assessment that ends an execution slice is told.
const SLICE_ENDING: &str = "Execution slice is ending; preserve current work for continuation.";
/// What a person reads when the goal check picked `BLOCKED`, or `DONE` while a
/// statement is unmet.
pub(crate) const GOAL_BLOCKED: &str = "The goal check judged this task blocked, or done while a statement is unmet. Tell the fleet what the task needs with `agentsfleet fleet steer`, or change what counts as done in the browser.";
/// What a person reads when a run finished and the check asked for completion.
pub(super) const COMPLETED: &str = "The action group finished and the goal assessment requested completion. Native publication and validation checks will confirm the final task status.";
/// What a person reads when a run finished and the check asked the task to wait.
pub(super) const WAITING: &str =
    "The action group finished. The task is waiting for its recorded dependency to complete.";
/// What a person reads when a `CONTINUE` or `WAIT` missed its threshold.
pub(super) const GOAL_UNCERTAIN: &str = "The goal check was not sure what this task should do next, so it stopped. Tell the fleet how to go on with `agentsfleet fleet steer`.";

/// Tracks the transcript index separating already-assessed work from the
/// current unassessed action group across multi-step boundary evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AssessedMark {
    At(usize),
    ResetOnNextStep,
}

/// A durable task's additions to its root loop: inputs, confirmed effects, and
/// `model_nanos` checked every step, with goal assessments deferred to answers,
/// slice yields, and explicit publication boundaries.
pub(super) struct DurableTask;

impl<'s, 'run> guffbolt::Extension<Harness<'s, 'run>> for DurableTask {
    fn budget(&self, root: &Harness<'s, 'run>) -> Budget {
        if root.task.is_none() {
            return Budget::Unbounded;
        }
        root.durable_task_execution_budget()
            .map_or(Budget::Spent, Budget::Within)
    }

    fn budget_spent(&mut self, root: &mut Harness<'s, 'run>) {
        // An interrupted group never carries a prior group's completion authority.
        root.durable_task_report = None;
    }

    async fn before_model(
        &mut self,
        root: &mut Harness<'s, 'run>,
        _: u64,
        state: &guffbolt::DriveState,
    ) -> Option<Ending> {
        if matches!(root.assessed_mark, AssessedMark::ResetOnNextStep) {
            root.assessed_mark = AssessedMark::At(root.transcript.messages().len());
        }
        if root.incorporate_durable_task_inputs().await.is_err()
            || root.reconcile_durable_task_effects().await.is_err()
            || root.answer_durable_task_inputs().await.is_err()
        {
            return Some(Ending::Stopped);
        }
        if root.durable_task_model_budget_exhausted() {
            root.durable_task_report = None;
            return Some(Ending::Stopped);
        }
        if root.durable_task_yield_due() {
            let last_answer = last_assistant_answer(&root.transcript);
            return Some(
                root.assess_durable_task(SLICE_ENDING, &last_answer)
                    .await
                    .unwrap_or(Ending::Stopped),
            );
        }
        root.save_boundary(state).await
    }

    fn after_step(&mut self, _root: &Harness<'s, 'run>, step: &Step) -> Option<Ending> {
        (!step.finished || step.cut).then_some(Ending::Stopped)
    }

    async fn on_answer(&mut self, root: &mut Harness<'s, 'run>, answer: &str) -> Answer {
        if root.incorporate_durable_task_inputs().await.is_err()
            || root.reconcile_durable_task_effects().await.is_err()
        {
            return Answer::End(Ending::Stopped);
        }
        if root.durable_task_model_budget_exhausted() {
            root.durable_task_report = None;
            return Answer::End(Ending::Stopped);
        }
        if let Some(ending) = root.assess_durable_task(answer, answer).await {
            return Answer::End(ending);
        }
        if root
            .durable_task_report
            .as_ref()
            .is_some_and(|report| report.disposition == DurableTaskDisposition::Continue)
        {
            return Answer::Continue(CONTINUE.to_owned());
        }
        Answer::Accept
    }

    async fn after_group(&mut self, root: &mut Harness<'s, 'run>) -> Option<Ending> {
        if root.incorporate_durable_task_inputs().await.is_err()
            || root.reconcile_durable_task_effects().await.is_err()
        {
            return Some(Ending::Stopped);
        }
        if root.durable_task_model_budget_exhausted() {
            root.durable_task_report = None;
            return Some(Ending::Stopped);
        }
        if root.group_invoked_publication() {
            return root.assess_durable_task("", "").await;
        }
        None
    }
}

impl Harness<'_, '_> {
    /// True when the task's cumulative paid-model usage reached or exceeded
    /// its configured `model_nanos` allowance.
    pub(super) fn durable_task_model_budget_exhausted(&self) -> bool {
        self.task
            .as_ref()
            .and_then(|prepared| prepared.inputs.current_durable_task.as_ref())
            .is_some_and(|task| {
                task.limits.model_nanos > 0 && task.usage.model_nanos >= task.limits.model_nanos
            })
    }

    /// True when the action group just completed invoked an explicit repair
    /// publication boundary (`propose_change`).
    pub(super) fn group_invoked_publication(&self) -> bool {
        self.transcript.group().iter().any(|message| {
            matches!(
                message,
                Message::Assistant { calls, .. }
                    if calls.iter().any(|call| call.name == super::publication::NAME)
            )
        })
    }

    /// A restored driver returns its saved question before it reaches the model
    /// or the regular input hook. Read the task's accepted inputs before that
    /// exit. Only `ask_user` can take a steer as its answer; access requests
    /// continue through their own decision path.
    pub(super) async fn take_waiting_task_input(&mut self) -> bool {
        let Some(waiting) = self.driver.waiting().filter(|_| self.task.is_some()) else {
            return true;
        };
        let call = self.transcript.messages().iter().rev().find_map(|message| {
            if let Message::Assistant { calls, .. } = message {
                calls.iter().find(|call| call.id == waiting.call_id)
            } else {
                None
            }
        });
        if call.is_none_or(|call| call.name != afr_tools::catalog::ASK_USER.name()) {
            return true;
        }
        let Some(budget) = self.durable_task_execution_budget() else {
            return false;
        };
        let stop = self.stop.clone();
        tokio::select! {
            biased;
            () = stop.cancelled() => false,
            result = tokio::time::timeout(budget, self.incorporate_durable_task_inputs()) => matches!(result, Ok(Ok(()))),
        }
    }

    /// Judges the group just run from `evidence`; a run the check ends replies
    /// with what the model `said`, if anything, and the check's own words.
    pub(super) async fn assess_durable_task(
        &mut self,
        evidence: &str,
        said: &str,
    ) -> Option<Ending> {
        self.task.as_ref()?;
        let Some(assignment) = self.shared.decision else {
            return Some(Ending::Stopped);
        };
        let Judged { report, next } = match self.assess_group(assignment, evidence).await {
            Ok(judged) => judged,
            Err(Unassessed::Stopped) => return Some(Ending::Stopped),
            Err(Unassessed::Evidence(failure)) => {
                self.durable_task_report = None;
                tracing::warn!(event = "task_evidence_unavailable", error_code = %failure.code());
                return Some(Ending::Stopped);
            }
            Err(Unassessed::Goal(failure)) => {
                self.durable_task_report = None;
                tracing::warn!(event = "task_goal_unavailable", error_code = %failure.code());
                return Some(Ending::Stopped);
            }
        };
        self.durable_task_report = Some(report);
        self.assessed_mark = AssessedMark::ResetOnNextStep;
        match next {
            GoalNext::Continue if !self.durable_task_yield_due() => None,
            next => Some(Ending::Answered(reply(next, said))),
        }
    }
}
