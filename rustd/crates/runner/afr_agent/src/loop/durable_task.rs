//! What a durable task adds to its root loop, and the steps it adds.
//!
//! Only the root assesses completed action groups; children cannot settle goals.

use super::{Ending, Harness, durable_task_evidence::Unassessed};
use crate::decision::goal::Judged;
use af_wire::decision::{GoalNext, GoalStop};
use af_wire::durable_task::{
    DurableTaskDisposition, DurableTaskInputMode, DurableTaskInputReceiptInput,
    DurableTaskInputsQuery,
};
use guffbolt::{Budget, Step};

/// What becomes of a task's answer, a failure being the provider's.
type Answer = guffbolt::Answer<af_providers::Error>;

/// What the model is told when its goal assessment says to go on.
const CONTINUE: &str = "The accepted task goal remains incomplete. Continue the next bounded action group using the current evidence.";
/// What the assessment that ends an execution slice is told.
const SLICE_ENDING: &str = "Execution slice is ending; preserve current work for continuation.";
/// What a person reads when the goal check picked `BLOCKED`, or `DONE` while a
/// statement is unmet. The policy holds no `BLOCKED` threshold, so this names
/// what the check judged, not a verdict.
pub(crate) const GOAL_BLOCKED: &str = "The goal check judged this task blocked, or done while a statement is unmet. Tell the fleet what the task needs with `agentsfleet fleet steer`, or change what counts as done in the browser.";
/// What a person reads when a run finished and the check asked for completion.
const COMPLETED: &str = "The action group finished and the goal assessment requested completion. Native publication and validation checks will confirm the final task status.";
/// What a person reads when a run finished and the check asked the task to wait.
const WAITING: &str =
    "The action group finished. The task is waiting for its recorded dependency to complete.";
/// What a person reads when a `CONTINUE` or `WAIT` missed its threshold.
const GOAL_UNCERTAIN: &str = "The goal check was not sure what this task should do next, so it stopped. Tell the fleet how to go on with `agentsfleet fleet steer`.";

/// A durable task's additions to its root loop: its inputs and confirmed
/// effects read before each model call, its goal assessed after each action
/// group, and its execution slice as the loop's budget. The loop itself
/// (`guffbolt::drive`) knows none of this.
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
        if root.incorporate_durable_task_inputs().await.is_err()
            || root.reconcile_durable_task_effects().await.is_err()
            || root.answer_durable_task_inputs().await.is_err()
        {
            return Some(Ending::Stopped);
        }
        if root.durable_task_yield_due() {
            let last_answer = last_assistant_answer(&root.transcript);
            return Some(
                // The slice's prompt is the check's evidence, never the
                // person's reply.
                root.assess_durable_task(SLICE_ENDING, &last_answer)
                    .await
                    .unwrap_or(Ending::Stopped),
            );
        }
        root.save_boundary(state).await
    }

    fn after_step(&mut self, _root: &Harness<'s, 'run>, step: &Step) -> Option<Ending> {
        // A task never acts on a step its stream did not finish, or one cut at
        // its output limit.
        (!step.finished || step.cut).then_some(Ending::Stopped)
    }

    async fn on_answer(&mut self, root: &mut Harness<'s, 'run>, answer: &str) -> Answer {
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
        root.assess_durable_task("", "").await
    }
}

impl Harness<'_, '_> {
    /// A restored driver returns its saved question before it reaches the model
    /// or the regular input hook. Read the task's accepted inputs before that
    /// exit. Only `ask_user` can take a steer as its answer; access requests
    /// continue through their own decision path.
    pub(super) async fn take_waiting_task_input(&mut self) -> bool {
        let Some(waiting) = self.driver.waiting().filter(|_| self.task.is_some()) else {
            return true;
        };
        let call = self.transcript.messages().iter().rev().find_map(|message| {
            if let guffbolt::Message::Assistant { calls, .. } = message {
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
        // Tool results are data. Native report preparation independently reads
        // exact-head validation and refuses stale completion evidence.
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
        match next {
            GoalNext::Continue if !self.durable_task_yield_due() => None,
            next => Some(Ending::Answered(reply(next, said))),
        }
    }

    pub(super) async fn incorporate_durable_task_inputs(&mut self) -> crate::Result<()> {
        let Some(prepared) = self.task.as_mut() else {
            return Ok(());
        };
        let verbs = self.shared.run.verbs;
        // Always read the oldest unsettled source page. Advancing the message
        // cursor before all mixed-source replies are acknowledged can strand
        // an accepted conversation item while a later action completes.
        // Only inputs an ordinary run bound with `task_input` reach the task;
        // a message nobody bound is that run's to answer, never this one's.
        let mut inputs = read_inputs(
            verbs,
            self.shared.fencing_token,
            self.incorporated_input_sequence,
        )
        .await?;
        // A saved conversation can precede several native application receipts.
        // Read every immutable page before permitting another action; never jump
        // the local cursor to the latest native cursor without incorporation.
        loop {
            for input in &inputs.accepted_inputs {
                if input.sequence != self.incorporated_input_sequence.saturating_add(1) {
                    return Err(crate::decision::unavailable());
                }
                let answers_question = self.driver.waiting().is_some();
                if !answers_question {
                    let text = serde_json::json!({ "accepted_durable_task_input": input });
                    self.transcript.push(guffbolt::Message::User(
                        self.shared.scrub.clean(text.to_string()).into_inner(),
                    ));
                }
                // A replacement reconstructs already applied meaning from the same
                // immutable native receipt.
                if !input.applied {
                    record_input(
                        verbs,
                        self.shared.fencing_token,
                        input,
                        DurableTaskInputMode::ApplyHere,
                        None,
                    )
                    .await?;
                }
                if answers_question {
                    // Keep the saved question pending if its application was refused.
                    let answer = self.shared.scrub.text(&input.accepted_text).into_owned();
                    let _answered = self.driver.resume(&mut self.transcript, answer);
                }
                self.incorporated_input_sequence = input.sequence;
                if input.response_text.is_none() {
                    // This acknowledges incorporation, not a semantic completion.
                    // The ordinary report independently settles the final task
                    // outcome after capture and current native evidence checks.
                    record_input(verbs, self.shared.fencing_token, input, DurableTaskInputMode::Answered,
                        Some("Your input has been incorporated into the task's ongoing work. Its final status will follow the native completion and recovery checks.")).await?;
                }
            }
            let complete = inputs
                .current_durable_task
                .as_ref()
                .is_none_or(|task| self.incorporated_input_sequence >= task.input_sequence);
            if complete {
                break;
            }
            if inputs.accepted_inputs.is_empty() {
                return Err(crate::decision::unavailable());
            }
            inputs = read_inputs(
                verbs,
                self.shared.fencing_token,
                self.incorporated_input_sequence,
            )
            .await?;
        }
        // A head that moved with no new confirmed publication of this
        // task's was moved by another writer.
        let fresh = inputs.current_durable_task.as_ref();
        let moved_away = changed_head(prepared.inputs.current_durable_task.as_ref(), fresh)
            .is_some()
            && fresh.is_some_and(|task| {
                task.confirmed_effect_watermark == self.confirmed_effect_watermark
            });
        prepared.execution_deadline = inputs.execution_deadline;
        prepared.inputs = inputs;
        if moved_away {
            self.off_head = true;
            return Err(crate::decision::unavailable());
        }
        if let Some(task) = prepared.inputs.current_durable_task.as_mut() {
            if self.incorporated_input_sequence < task.input_sequence {
                return Err(crate::decision::unavailable());
            }
            task.covered_input_sequence = self.incorporated_input_sequence;
            task.confirmed_effect_watermark = self.confirmed_effect_watermark;
        }
        Ok(())
    }
}

/// The pull request head `fresh` names, when it is not the one `before` names.
pub(super) fn changed_head<'a>(
    before: Option<&af_wire::durable_task::DurableTaskContext<'_>>,
    fresh: Option<&'a af_wire::durable_task::DurableTaskContext<'_>>,
) -> Option<&'a str> {
    let (before, now) = target_head(before).zip(target_head(fresh))?;
    (before != now).then_some(now)
}

fn target_head<'a>(
    task: Option<&'a af_wire::durable_task::DurableTaskContext<'_>>,
) -> Option<&'a str> {
    match &task?.target {
        af_wire::durable_task::DurableTaskTarget::ExistingPr { head, .. } => Some(head.as_str()),
        af_wire::durable_task::DurableTaskTarget::ApiOnly => None,
    }
}

/// The reply a run that ends on the check's `next` gives: the model's own
/// final answer when it gave one, and for a stop, its cause after it.
pub(super) fn reply(next: GoalNext, said: &str) -> String {
    let said = said.trim();
    let stop = match next {
        GoalNext::Continue => {
            return if said.is_empty() {
                "continuing".to_owned()
            } else {
                format!("{said}\n\ncontinuing")
            };
        }
        GoalNext::Complete | GoalNext::Waiting if !said.is_empty() => return said.to_owned(),
        GoalNext::Complete => return COMPLETED.to_owned(),
        GoalNext::Waiting => return WAITING.to_owned(),
        GoalNext::Stopped(stop) => stop,
    };
    let cause = match stop {
        GoalStop::Blocked => GOAL_BLOCKED,
        GoalStop::Uncertain => GOAL_UNCERTAIN,
    };
    if said.is_empty() {
        cause.to_owned()
    } else {
        format!("{said}\n\n{cause}")
    }
}

fn last_assistant_answer(transcript: &guffbolt::Transcript) -> String {
    transcript
        .messages()
        .iter()
        .rev()
        .find_map(|message| match message {
            guffbolt::Message::Assistant { text, .. } if !text.trim().is_empty() => {
                Some(text.trim().to_owned())
            }
            _ => None,
        })
        .unwrap_or_default()
}

async fn record_input(
    verbs: &dyn afr_tools::RunVerbs,
    fencing_token: u64,
    input: &af_wire::durable_task::DurableTaskAcceptedInput,
    mode: DurableTaskInputMode,
    response: Option<&str>,
) -> crate::Result<()> {
    let receipt = verbs
        .durable_task_input_receipt(DurableTaskInputReceiptInput {
            fencing_token,
            operation_id: crate::decision::identity()?,
            source_turn_id: input.source_turn_id.clone(),
            item_id: input.item_id.clone(),
            durable_task: Some(input.durable_task.clone()),
            mode,
            response_text: response.map(str::to_owned),
        })
        .await
        .map_err(crate::decision::native)?;
    if receipt.item_id != input.item_id
        || receipt.mode != mode
        || mode == DurableTaskInputMode::ApplyHere
            && receipt.covered_input_sequence != Some(input.sequence)
    {
        return Err(crate::decision::unavailable());
    }
    Ok(())
}

async fn read_inputs(
    verbs: &dyn afr_tools::RunVerbs,
    fencing_token: u64,
    incorporated: u64,
) -> crate::Result<af_wire::durable_task::DurableTaskInputsResponse<'static>> {
    verbs
        .durable_task_inputs(DurableTaskInputsQuery {
            fencing_token,
            starting_after: None,
            after_input_sequence: Some(incorporated),
            limit: 4,
        })
        .await
        .map_err(crate::decision::native)
}
