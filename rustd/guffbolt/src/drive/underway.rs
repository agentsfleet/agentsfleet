//! The step whose calls are running, held outside the loop's own future.
//!
//! A budget that runs out drops that future wherever it is. A call that
//! already answered did its work, and its observer heard it end, so the step
//! and those answers must outlive the drop: a run resumed without them would
//! do the work again, and number its next calls over the ones that ran.

use super::DriveState;
use super::call::{CallsOutcome, Place, run_calls};
use crate::conversation::Conversation;
use crate::step::{Sleeping, Step, Waiting};

/// The step whose calls are running and what they answered so far; none
/// between steps.
#[derive(Default)]
pub(super) struct Underway(Option<(Step, CallsOutcome)>);

/// What a settled step's calls leave the loop to end on.
#[derive(Default)]
pub(super) struct Left {
    pub(super) asked: Option<Waiting>,
    pub(super) sleeping: Option<Sleeping>,
}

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

    /// Keeps the step and its answers in the transcript, counts it, and
    /// keeps the question it asked in `state`, whatever ended its calls.
    /// Settles nothing when no step was running.
    pub(super) fn settle<C: Conversation + ?Sized>(
        &mut self,
        conversation: &mut C,
        state: &mut DriveState,
    ) -> Left {
        let Some((step, outcome)) = self.0.take() else {
            return Left::default();
        };
        super::remember(conversation, step, outcome.results);
        state.completed();
        state.waiting.clone_from(&outcome.asked);
        Left {
            asked: outcome.asked,
            sleeping: outcome.sleeping,
        }
    }
}
