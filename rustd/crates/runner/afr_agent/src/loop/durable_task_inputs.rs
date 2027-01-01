//! Durable-task native input incorporation, receipt helpers, and goal reply formatting.

use af_wire::decision::{GoalNext, GoalStop};
use af_wire::durable_task::{
    DurableTaskAcceptedInput, DurableTaskContext, DurableTaskInputMode,
    DurableTaskInputReceiptInput, DurableTaskInputsQuery, DurableTaskInputsResponse,
    DurableTaskTarget,
};

use super::durable_task::{COMPLETED, GOAL_BLOCKED, GOAL_UNCERTAIN, WAITING};
use super::{Ending, Harness};

/// What `ask_user` reads when a stop came before the person was asked.
const UNASKED: &str = "[interrupted] The run stopped before anyone saw this question. Ask it \
                       again if you still need the answer.";
/// What an access request reads when a stop came while the run waited on it:
/// the call itself put it to a person, and a stop leaves it as it stands.
const UNDECIDED: &str = "[interrupted] The run stopped while it waited on this access request. \
                         Check whether it was granted before you ask again.";

impl Harness<'_, '_> {
    /// Settles the question a cut step asked, which the loop keeps when its
    /// budget or its stop ends it first. Out of time, the run ends on the
    /// question, so the person is asked it. Stopped, nobody is asked, and a
    /// question left waiting would take the task's next input as its answer,
    /// so the call reads here that it has none.
    pub(super) fn settle_question(&mut self, ending: Ending) -> Ending {
        if !matches!(ending, Ending::Stopped) {
            return ending;
        }
        if self.stop.is_cancelled() {
            let unanswered = if self.asks_the_person() {
                UNASKED
            } else {
                UNDECIDED
            };
            self.driver.resume(&mut self.transcript, unanswered);
            return ending;
        }
        self.driver
            .waiting()
            .cloned()
            .map_or(ending, Ending::Waiting)
    }

    pub(super) async fn incorporate_durable_task_inputs(&mut self) -> crate::Result<()> {
        if self.task.is_none() {
            return Ok(());
        }
        let verbs = self.shared.run.verbs;
        let mut inputs = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Err(crate::decision::unavailable()),
            res = read_inputs(
                verbs,
                self.shared.fencing_token,
                self.incorporated_input_sequence,
            ) => res?,
        };
        loop {
            for input in &inputs.accepted_inputs {
                self.incorporate_one_input(verbs, input).await?;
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
            inputs = tokio::select! {
                biased;
                () = self.stop.cancelled() => return Err(crate::decision::unavailable()),
                res = read_inputs(
                    verbs,
                    self.shared.fencing_token,
                    self.incorporated_input_sequence,
                ) => res?,
            };
        }
        if let Some(prepared) = self.task.as_mut() {
            let fresh = inputs.current_durable_task.as_ref();
            let moved_away = changed_head(prepared.inputs.current_durable_task.as_ref(), fresh)
                .is_some()
                && fresh.is_some_and(|task| {
                    task.confirmed_effect_watermark == self.confirmed_effect_watermark
                });
            preserve_committed_checkpoint(
                prepared.inputs.current_durable_task.as_ref(),
                inputs.current_durable_task.as_mut(),
            );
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
        }
        Ok(())
    }

    async fn incorporate_one_input(
        &mut self,
        verbs: &dyn afr_tools::RunVerbs,
        input: &DurableTaskAcceptedInput,
    ) -> crate::Result<()> {
        if self.stop.is_cancelled()
            || input.sequence != self.incorporated_input_sequence.saturating_add(1)
        {
            return Err(crate::decision::unavailable());
        }
        let answers_question = self.driver.waiting().is_some();
        if !input.applied {
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return Err(crate::decision::unavailable()),
                res = record_input(
                    verbs,
                    self.shared.fencing_token,
                    input,
                    DurableTaskInputMode::ApplyHere,
                    None,
                ) => res?,
            }
        }
        if answers_question {
            let answer = self.shared.mask(&input.accepted_text).into_owned();
            let _answered = self.driver.resume(&mut self.transcript, answer);
        } else {
            let text = serde_json::json!({ "accepted_durable_task_input": input });
            self.transcript.push(guffbolt::Message::user(
                self.shared.mask_owned(text.to_string()),
            ));
        }
        self.unmet_streak.reset();
        self.incorporated_input_sequence = input.sequence;
        if input.response_text.is_none() {
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return Err(crate::decision::unavailable()),
                res = record_input(
                    verbs,
                    self.shared.fencing_token,
                    input,
                    DurableTaskInputMode::Answered,
                    Some(
                        "Your input has been incorporated into the task's ongoing work. \
                         Its final status will follow the native completion and recovery checks.",
                    ),
                ) => res?,
            }
        }
        Ok(())
    }
}

/// Preserves a higher local committed checkpoint generation when a subsequent
/// `durable_task_inputs` read returns an older or absent checkpoint pointer.
pub(super) fn preserve_committed_checkpoint(
    previous: Option<&DurableTaskContext<'_>>,
    fresh: Option<&mut DurableTaskContext<'static>>,
) {
    let (Some(prev), Some(next)) = (previous, fresh) else {
        return;
    };
    let prev_gen = prev.checkpoint_generation.unwrap_or(0);
    let next_gen = next.checkpoint_generation.unwrap_or(0);
    if prev.checkpoint_id.is_some() && prev_gen > next_gen {
        next.checkpoint_id = prev
            .checkpoint_id
            .as_ref()
            .map(|id| id.as_ref().to_owned().into());
        next.checkpoint_generation = prev.checkpoint_generation;
    }
}

/// The pull request head `fresh` names, when it is not the one `before` names.
pub(super) fn changed_head<'a>(
    before: Option<&DurableTaskContext<'_>>,
    fresh: Option<&'a DurableTaskContext<'_>>,
) -> Option<&'a str> {
    let (before, now) = target_head(before).zip(target_head(fresh))?;
    (before != now).then_some(now)
}

fn target_head<'a>(task: Option<&'a DurableTaskContext<'_>>) -> Option<&'a str> {
    match &task?.target {
        DurableTaskTarget::ExistingPr { head, .. } => Some(head.as_str()),
        DurableTaskTarget::ApiOnly => None,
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

pub(super) fn last_assistant_answer(transcript: &guffbolt::Transcript) -> String {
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
    input: &DurableTaskAcceptedInput,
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
) -> crate::Result<DurableTaskInputsResponse<'static>> {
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
