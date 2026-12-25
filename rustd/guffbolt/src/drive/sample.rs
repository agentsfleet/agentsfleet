//! One model call, from its start to its end, which its observer hears once
//! however the call ends.

use std::marker::PhantomData;
use std::time::Instant;

use tracing::{Instrument as _, Span};

use crate::conversation::Conversation;
use crate::observe::{Observe, StepEnd, StepOutcome};
use crate::step::{Ending, Step};
use crate::window::{Fitted, Window};
use guffbolt_ai::{Model as _, Request};

/// What the model answers call `number`, sent the window fitted for it, or
/// how the loop ends when it answers no step. A call the conversation asks to
/// refit is made once more, over a window fitted again.
pub(super) async fn asked<C: Conversation + ?Sized>(
    conversation: &mut C,
    number: u64,
) -> Result<Step, Ending<C::Failure>> {
    let mut refitted = false;
    loop {
        let window = match conversation.window().await {
            Fitted::Ready(window) => window,
            Fitted::Failed(failure) => return Err(Ending::Failed(failure)),
            Fitted::Stopped => return Err(Ending::Stopped),
        };
        conversation.transcript().begin_group();
        match sample(conversation, number, window).await {
            None => return Err(Ending::Stopped),
            Some(Ok(step)) => return Ok(step),
            Some(Err(failure)) => {
                if refitted || !conversation.refit(&failure) {
                    return Err(Ending::Failed(failure));
                }
                refitted = true;
            }
        }
    }
}

/// Makes model call `number`: the embedder's request, sending `window` and
/// offering its tools, streamed from its model inside the observer's span and
/// raced against the loop's stop. `None` when the loop was stopped before the
/// step was read. The window goes with the call, before any tool runs.
async fn sample<C: Conversation + ?Sized>(
    conversation: &C,
    number: u64,
    window: Window,
) -> Option<Result<Step, C::Failure>> {
    let observer = conversation.observer();
    let open = Open::start(observer, number);
    let offered = conversation.offered();
    let request = conversation.request(&window, &offered);
    let instructions = conversation.instructions(&request);
    let stream = conversation.model().stream(Request {
        instructions: &instructions,
        ..request
    });
    let reading = Step::read(stream, observer).instrument(open.span.clone());
    let read = tokio::select! {
        biased;
        () = conversation.stop().cancelled() => None,
        read = reading => Some(read),
    }?;
    open.ended(match &read {
        Ok(step) => StepOutcome::Read(step),
        Err(failure) => StepOutcome::Failed(failure),
    });
    Some(read)
}

/// One model call between its start and its end, which comes once: as it was
/// read, or stopped when the guard is dropped first, by the loop's stop, by
/// its budget or with the loop's own future.
struct Open<'a, O: Observe<F> + ?Sized, F> {
    observer: &'a O,
    number: u64,
    span: Span,
    started: Instant,
    ended: bool,
    failure: PhantomData<fn(F)>,
}

impl<'a, O: Observe<F> + ?Sized, F> Open<'a, O, F> {
    /// Tells `observer` that model call `number` starts.
    fn start(observer: &'a O, number: u64) -> Self {
        Self {
            observer,
            number,
            span: observer.step_started(number),
            started: Instant::now(),
            ended: false,
            failure: PhantomData,
        }
    }

    /// Ends the call as `outcome`.
    fn ended(mut self, outcome: StepOutcome<'_, F>) {
        self.end(outcome);
    }

    /// Ends the call, unless it already ended.
    fn end(&mut self, outcome: StepOutcome<'_, F>) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        self.observer.step_ended(StepEnd {
            number: self.number,
            span: &self.span,
            duration: self.started.elapsed(),
            outcome,
        });
    }
}

impl<O: Observe<F> + ?Sized, F> Drop for Open<'_, O, F> {
    fn drop(&mut self) {
        self.end(StepOutcome::Stopped);
    }
}
