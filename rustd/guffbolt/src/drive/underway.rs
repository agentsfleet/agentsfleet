//! The step whose calls are running or whose answer is being judged, held
//! outside the loop's own future.
//!
//! A budget that runs out drops that future wherever it is. A call that
//! already answered did its work, and its observer heard it end, so the step
//! and those answers must outlive the drop: a run resumed without them would
//! do the work again, and number its next calls over the ones that ran. An
//! answer the model gave is kept the same way.

use super::DriveState;
use super::call::{CallsOutcome, Place, run_calls};
use crate::conversation::Conversation;
use crate::step::Step;

/// The step the loop is not done with and what its calls answered so far; none
/// between steps.
#[derive(Default)]
pub(super) struct Underway(Option<(Step, CallsOutcome)>);

impl Underway {
    /// Runs the calls of `step`, at `at`, holding each answer here as it
    /// comes.
    pub(super) async fn run<C: Conversation + ?Sized>(
        &mut self,
        conversation: &mut C,
        step: Step,
        at: Place<'_>,
    ) {
        let (step, outcome) = self.0.insert((step, CallsOutcome::default()));
        run_calls(conversation, step, at, outcome).await;
    }

    /// Holds `step`, which called nothing, while its answer is judged, and
    /// answers what it said, scrubbed by the embedder.
    pub(super) fn hold<C: Conversation + ?Sized>(
        &mut self,
        conversation: &C,
        mut step: Step,
    ) -> String {
        conversation.scrub(&mut step.text, &mut step.calls);
        let said = step.text.clone();
        self.0 = Some((step, CallsOutcome::default()));
        said
    }

    /// Keeps the step and its answers in the transcript, counts it, and keeps
    /// the question it asked in `state`, whatever ended its calls. Answers
    /// what the calls leave the loop to end on, and settles nothing when no
    /// step was running.
    pub(super) fn settle<C: Conversation + ?Sized>(
        &mut self,
        conversation: &mut C,
        state: &mut DriveState,
    ) -> CallsOutcome {
        let Some((step, mut outcome)) = self.0.take() else {
            return CallsOutcome::default();
        };
        outcome.keep_answered(&step.calls);
        super::remember(conversation, step, std::mem::take(&mut outcome.results));
        state.completed();
        state.waiting.clone_from(&outcome.asked);
        state.answered_before = outcome.answered_before;
        outcome
    }
}
