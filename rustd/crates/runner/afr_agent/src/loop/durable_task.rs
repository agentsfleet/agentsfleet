//! What a durable task adds to its root loop, and the steps it adds.
//!
//! Only the root assesses boundary completions and slice yields; children
//! cannot settle goals. Per-step `after_group` keeps input incorporation,
//! and effect reconciliation active while deferring decision-model calls to
//! answers, slice yields, and publication boundaries.

use af_wire::decision::GoalNext;
use af_wire::durable_task::{DurableTaskDisposition, DurableTaskReport};
use guffbolt::{Budget, Message, Step};

use super::durable_task_evidence::Unassessed;
pub(super) use super::durable_task_inputs::{changed_head, last_assistant_answer, reply};
use super::stopped::{EVIDENCE_UNAVAILABLE, NO_GOAL_CHECK, SUMMARY_CUT, TIME_SPENT, unjudged};
use super::{Ending, Harness};
use crate::decision::{goal::Judged, is_cut};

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
/// Consecutive identical unmet goal checks with no new group progress before
/// escalating the task to the person (`Indy`, Dec 31, 2026).
// limit: DT12
pub(super) const UNMET_GOAL_REPEAT_LIMIT: u8 = 2;
/// What a person reads when the goal check repeatedly returns the same unmet
/// condition with no new progress.
pub(crate) const GOAL_NO_PROGRESS: &str = "The goal check returned the same unmet condition twice with no new progress, so this task paused for your decision. Tell the fleet how to proceed or adjust the goal with `agentsfleet fleet steer`, or change what counts as done in the browser.";

/// Tracks consecutive identical unmet-statement rejections with unchanged
/// action-group evidence so a contradictory goal escalates to a person.
#[derive(Debug, Default)]
pub(super) struct UnmetStreak {
    unmet: Vec<String>,
    digest: String,
    count: u8,
}

impl UnmetStreak {
    /// Updates the streak for a `Continue` check; returns `true` when it hits
    /// [`UNMET_GOAL_REPEAT_LIMIT`].
    fn record_unmet(&mut self, unmet: Vec<String>, digest: String) -> bool {
        if unmet.is_empty() {
            *self = Self::default();
            return false;
        }
        if self.unmet == unmet && self.digest == digest {
            self.count = self.count.saturating_add(1);
        } else {
            self.unmet = unmet;
            self.digest = digest;
            self.count = 1;
        }
        self.count >= UNMET_GOAL_REPEAT_LIMIT
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

fn no_progress_reply(said: &str, unmet: &[String]) -> String {
    let said = said.trim();
    let list = unmet.join(", ");
    let notice = if list.is_empty() {
        GOAL_NO_PROGRESS.to_owned()
    } else {
        format!("{GOAL_NO_PROGRESS}\n\nUnmet statements: {list}")
    };
    if said.is_empty() {
        notice
    } else {
        format!("{said}\n\n{notice}")
    }
}

/// Tracks the transcript index separating already-assessed work from the
/// current unassessed action group across multi-step boundary evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AssessedMark {
    At(usize),
    ResetOnNextStep,
}

/// A durable task's additions to its root loop: inputs and confirmed effects
/// handled every step, with goal assessments deferred to answers, slice
/// yields, and explicit publication boundaries.
#[derive(Debug, Default)]
pub(super) struct DurableTask {
    /// Whether the last step ended the run because the model's reply was cut.
    pub(super) reply_cut: bool,
    /// Whether the slice's working budget expired mid-work after inputs were
    /// taken, so the run should yield cleanly as `Continue` instead of
    /// hard-blocking as an unverified failure (`DT05`).
    pub(super) slice_overrun: bool,
    /// Whether `before_model` finished taking task state and answering inputs
    /// at least once during this slice.
    work_started: bool,
}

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
        if self.work_started && !root.stop.is_cancelled() && root.out_of_time == TIME_SPENT {
            self.slice_overrun = true;
        } else {
            root.stops_for(root.out_of_time);
        }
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
        let taken = async {
            root.take_task_state().await?;
            root.answer_durable_task_inputs().await
        };
        if let Err(failure) = taken.await {
            return Some(root.unread(&failure));
        }
        self.work_started = true;
        if root.durable_task_yield_due() {
            let last_answer = last_assistant_answer(&root.transcript);
            return Some(
                root.assess_durable_task(SLICE_ENDING, &last_answer, false)
                    .await
                    .unwrap_or(Ending::Stopped),
            );
        }
        root.save_boundary(state).await
    }

    fn after_step(&mut self, _root: &Harness<'s, 'run>, step: &Step) -> Option<Ending> {
        self.reply_cut = !step.finished || step.cut;
        self.reply_cut.then_some(Ending::Stopped)
    }

    async fn on_answer(&mut self, root: &mut Harness<'s, 'run>, answer: &str) -> Answer {
        if let Err(failure) = root.take_task_state().await {
            return Answer::End(root.unread(&failure));
        }
        if let Some(ending) = root.assess_durable_task(answer, answer, true).await {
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
        if let Err(failure) = root.take_task_state().await {
            return Some(root.unread(&failure));
        }
        if root.group_invoked_publication() {
            return root.assess_durable_task("", "", true).await;
        }
        None
    }
}

impl Harness<'_, '_> {
    /// Builds a continuation report when a slice runs out of time mid-work so
    /// the daemon keeps the durable task `Ready` for its next slice instead of
    /// hard-blocking it as unverified (`DT05`).
    pub(super) fn slice_yield_report(&self) -> Option<DurableTaskReport> {
        if self.off_head {
            return None;
        }
        let task = self.task.as_ref()?.inputs.current_durable_task.as_ref()?;
        Some(DurableTaskReport {
            durable_task: crate::decision::version(task),
            disposition: DurableTaskDisposition::Continue,
            decision_call_id: None,
            checkpoint_id: None,
            covered_input_sequence: self.incorporated_input_sequence,
            effect_watermark: self.confirmed_effect_watermark,
        })
    }

    /// Takes the task's new inputs, then its confirmed effects, until neither
    /// read finds an input the run has not taken.
    async fn take_task_state(&mut self) -> crate::Result<()> {
        loop {
            self.incorporate_durable_task_inputs().await?;
            if !self.reconcile_durable_task_effects().await? {
                return Ok(());
            }
        }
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

    /// Whether the run waits on a question `ask_user` put, rather than on an
    /// access request or on nothing.
    pub(super) fn asks_the_person(&self) -> bool {
        let Some(waiting) = self.driver.waiting() else {
            return false;
        };
        let call = self.transcript.messages().iter().rev().find_map(|message| {
            if let Message::Assistant { calls, .. } = message {
                calls.iter().find(|call| call.id == waiting.call_id)
            } else {
                None
            }
        });
        call.is_some_and(|call| call.name == afr_tools::catalog::ASK_USER.name())
    }

    /// A restored driver returns its saved question before it reaches the model
    /// or the regular input hook. Read the task's accepted inputs before that
    /// exit. Only `ask_user` can take a steer as its answer; access requests
    /// continue through their own decision path. Returns the run's end when the
    /// inputs could not be read.
    pub(super) async fn take_waiting_task_input(&mut self) -> Option<Ending> {
        if self.task.is_none() || !self.asks_the_person() {
            return None;
        }
        let Some(budget) = self.durable_task_execution_budget() else {
            return Some(self.stopped(TIME_SPENT));
        };
        let stop = self.stop.clone();
        let taken = tokio::select! {
            biased;
            () = stop.cancelled() => return Some(Ending::Stopped),
            taken = tokio::time::timeout(budget, self.incorporate_durable_task_inputs()) => taken,
        };
        match taken {
            Ok(Ok(())) => None,
            Ok(Err(failure)) => Some(self.unread(&failure)),
            Err(_elapsed) => Some(self.stopped(TIME_SPENT)),
        }
    }

    /// Judges the group just run from `evidence`; a run the check ends replies
    /// with what the model `said`, if anything, and the check's own words.
    /// `count_unmet` is `false` for slice-ending checks that re-judge the
    /// prior group purely because the time budget expired before a new step.
    pub(super) async fn assess_durable_task(
        &mut self,
        evidence: &str,
        said: &str,
        count_unmet: bool,
    ) -> Option<Ending> {
        self.task.as_ref()?;
        let Some(assignment) = self.shared.decision else {
            let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
            tracing::warn!(
                event = "task_goal_unavailable",
                error_code,
                reason = NO_GOAL_CHECK
            );
            return Some(self.stopped(NO_GOAL_CHECK));
        };
        let Judged {
            mut report,
            next,
            unmet,
        } = match self.assess_group(assignment, evidence).await {
            Ok(judged) => judged,
            Err(Unassessed::Stopped) => return Some(Ending::Stopped),
            Err(Unassessed::Evidence(failure)) => {
                self.durable_task_report = None;
                let reason = if is_cut(&failure) {
                    SUMMARY_CUT
                } else {
                    EVIDENCE_UNAVAILABLE
                };
                let error_code = failure.code().as_str();
                tracing::warn!(event = "task_evidence_unavailable", error_code, reason);
                return Some(self.stopped(reason));
            }
            Err(Unassessed::Goal(failure)) => {
                self.durable_task_report = None;
                let reason = unjudged(&failure);
                let error_code = failure.code().as_str();
                tracing::warn!(event = "task_goal_unavailable", error_code, reason);
                return Some(self.stopped(reason));
            }
        };
        if count_unmet && matches!(next, GoalNext::Continue) {
            let digest = self.action_group_digest();
            if self.unmet_streak.record_unmet(unmet.clone(), digest) {
                let streak = self.unmet_streak.count;
                let unmet_joined = unmet.join(",");
                tracing::warn!(
                    event = "task_goal_no_progress_escalated",
                    streak,
                    unmet = %unmet_joined,
                );
                self.unmet_streak.reset();
                report.disposition = DurableTaskDisposition::Blocked;
                report.decision_call_id = None;
                self.durable_task_report = Some(report);
                self.assessed_mark = AssessedMark::ResetOnNextStep;
                return Some(Ending::Answered(no_progress_reply(said, &unmet)));
            }
        } else if count_unmet {
            self.unmet_streak.reset();
        }
        self.durable_task_report = Some(report);
        self.assessed_mark = AssessedMark::ResetOnNextStep;
        match next {
            GoalNext::Continue if !self.durable_task_yield_due() => None,
            next => Some(Ending::Answered(reply(next, said))),
        }
    }
}

#[cfg(test)]
mod unmet_streak_tests {
    use super::{GOAL_NO_PROGRESS, UNMET_GOAL_REPEAT_LIMIT, UnmetStreak, no_progress_reply};

    #[test]
    fn escalates_on_second_identical_unmet_group_and_resets_on_progress() {
        let mut streak = UnmetStreak::default();
        assert_eq!(UNMET_GOAL_REPEAT_LIMIT, 2);
        // First identical unmet group continues.
        assert!(!streak.record_unmet(vec!["file_created".to_owned()], "digest-a".to_owned()));
        // Second identical unmet group with unchanged evidence escalates.
        assert!(streak.record_unmet(vec!["file_created".to_owned()], "digest-a".to_owned()));

        // A changed evidence digest resets the streak to 1.
        streak.reset();
        assert!(!streak.record_unmet(vec!["file_created".to_owned()], "digest-a".to_owned()));
        assert!(!streak.record_unmet(vec!["file_created".to_owned()], "digest-b".to_owned()));
        assert!(streak.record_unmet(vec!["file_created".to_owned()], "digest-b".to_owned()));

        // A changed unmet set resets the streak to 1.
        streak.reset();
        assert!(!streak.record_unmet(vec!["stmt-1".to_owned()], "digest-a".to_owned()));
        assert!(!streak.record_unmet(vec!["stmt-2".to_owned()], "digest-a".to_owned()));

        // Empty unmet clears the streak.
        assert!(!streak.record_unmet(Vec::new(), "digest-a".to_owned()));

        let msg = no_progress_reply("Checked again.", &["file_created".to_owned()]);
        assert!(msg.contains("Checked again."));
        assert!(msg.contains(GOAL_NO_PROGRESS));
        assert!(msg.contains("Unmet statements: file_created"));

        assert_eq!(no_progress_reply("", &[]), GOAL_NO_PROGRESS);
    }
}
