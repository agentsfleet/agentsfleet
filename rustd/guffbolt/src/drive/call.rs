//! A step's tool calls, in order, and each one from its start to its end:
//! opened before it runs or is refused, run inside the observer's span
//! against the loop's stop, and ended exactly once.
//!
//! A subagent call answers with an order rather than its result; the order
//! runs here, inside the call, in the place of the loop that made it, so the
//! observer hears the call end once, with what the model reads.

use std::future::ready;
use std::time::Instant;

use tracing::{Instrument as _, Span};

use super::Mark;
use super::parallel::{is_read_only_parallel, run_read_only_batch};
use crate::agents::{Caller, Me, SPAWN_AGENT};
use crate::conversation::Conversation;
use crate::observe::{CallEnd, Observe};
use crate::step::{Sleeping, Step, Waiting};
use crate::tool::{ErrorCode, ToolFuture, ToolOutput};
use crate::transcript::CallRef;
use guffbolt_ai::{Call, Message, Part};

/// What a second question in one step reads back: one is asked at a time.
const ONE_QUESTION: &str = "another call of this step already asked the person a question; \
                            ask this one after the answer arrives";

/// Where a step's calls sit: the conversation's step number, the newest
/// input's mark when it began, and the loop that asked.
#[derive(Clone, Copy)]
pub(super) struct Place<'a> {
    pub(super) step: u64,
    pub(super) mark: Option<&'a Mark>,
    pub(super) me: Me,
}

/// Whether a step's calls paused the loop for a person's answer or yielded to
/// sleep on an armed timer.
pub(super) struct CallsOutcome {
    pub(super) results: Vec<Message>,
    pub(super) asked: Option<Waiting>,
    pub(super) sleeping: Option<Sleeping>,
}

/// Runs the calls of `step`, at `at`, in order, or answers each unrun when
/// the step was cut, and answers their results: fewer than its calls when
/// the loop was stopped partway. Each call is dispatched with its
/// [`CallRef`], and ends carrying the newest input's mark when the step
/// began. A call that asked the person a question has no result yet: it is
/// the question the run waits on, and a second question in the same step is
/// answered that one is asked at a time. A call that yields the turn records
/// its result in the transcript and settles the loop as [`crate::Ending::Sleeping`]
/// once the step finishes. A step that starts a child keeps a copy of the
/// transcript before it, which a child forked from this loop starts from.
pub(super) async fn run_calls<C: Conversation + ?Sized>(
    conversation: &mut C,
    step: &Step,
    at: Place<'_>,
) -> CallsOutcome {
    let mut outcome = CallsOutcome {
        results: Vec::with_capacity(step.calls.len()),
        asked: None,
        sleeping: None,
    };
    let spawns = !step.cut && step.calls.iter().any(|call| call.name == SPAWN_AGENT);
    let history = if spawns {
        conversation.transcript().messages().to_vec()
    } else {
        Vec::new()
    };
    let mut cursor = 0;
    while let Some(call) = step.calls.get(cursor) {
        let index = u64::try_from(cursor).unwrap_or(u64::MAX);
        if !step.cut {
            let remaining = step.calls.get(cursor..).unwrap_or_default();
            let count = remaining
                .iter()
                .take_while(|next| is_read_only_parallel(next))
                .count();
            if count > 1 {
                let (batch, _) = remaining.split_at(count);
                let (completed, stopped) =
                    run_read_only_batch(&*conversation, batch, index, at, &history).await;
                for (batch_call, output) in batch.iter().zip(completed) {
                    record_output(conversation, batch_call, output, &mut outcome).await;
                }
                if stopped {
                    break;
                }
                cursor += count;
                continue;
            }
        }
        cursor += 1;
        let call_ref = CallRef {
            step: at.step,
            index,
            call_id: call.id.clone(),
        };
        let lent = Lent {
            call_ref: &call_ref,
            mark: at.mark,
            me: at.me,
            history: &history,
        };
        let Some(output) = run(&*conversation, call, lent, step.cut).await else {
            break;
        };
        record_output(conversation, call, output, &mut outcome).await;
    }
    outcome
}

async fn record_output<C: Conversation + ?Sized>(
    conversation: &mut C,
    call: &Call,
    mut output: ToolOutput,
    outcome: &mut CallsOutcome,
) {
    if let Some(question) = output.asks.take() {
        if outcome.asked.is_none() {
            outcome.asked = Some(Waiting {
                call_id: call.id.clone(),
                question,
            });
            conversation.called().await;
            return;
        }
        output = ToolOutput::failed(ErrorCode::QUESTION_PENDING, ONE_QUESTION);
    }
    if output.yields_turn() && outcome.sleeping.is_none() {
        outcome.sleeping = Some(Sleeping {
            call_id: call.id.clone(),
            summary: output.text.clone(),
        });
    }
    let mut parts = Vec::with_capacity(1 + output.media.len());
    parts.push(Part::Text(output.text));
    parts.extend(output.media.into_iter().map(Part::Media));
    outcome.results.push(Message::ToolResult {
        call_id: call.id.clone(),
        parts,
    });
    conversation.called().await;
}

/// What one call is run with: where it sits, the newest input's mark when its
/// step began, the loop that made it, and that loop's transcript before the
/// step when the step starts a child.
#[derive(Clone, Copy)]
pub(super) struct Lent<'a> {
    pub(super) call_ref: &'a CallRef,
    pub(super) mark: Option<&'a Mark>,
    pub(super) me: Me,
    pub(super) history: &'a [Message],
}

/// Runs `call` as `lent` places it, or answers it unrun when its step was
/// `cut` at the output limit, its arguments possibly incomplete. `None` when
/// the loop was stopped before the call started or while it ran.
pub(super) async fn run<C: Conversation + ?Sized>(
    conversation: &C,
    call: &Call,
    lent: Lent<'_>,
    cut: bool,
) -> Option<ToolOutput> {
    let stop = conversation.stop();
    if stop.is_cancelled() {
        return None;
    }
    // Opened before its work exists, so the work is always dropped first:
    // a call the work's own drop ends, such as one inside it, ends before
    // this one.
    let open = Open::start(conversation.observer(), call, lent.call_ref, lent.mark);
    let work: ToolFuture<'_> = if cut {
        Box::pin(ready(ToolOutput::cut(&call.name)))
    } else {
        conversation.dispatch(call, lent.call_ref)
    };
    let work = ordered(conversation, work, lent).instrument(open.span.clone());
    let output = tokio::select! {
        biased;
        () = stop.cancelled() => None,
        output = work => Some(output),
    }?;
    Some(open.answered(output))
}

/// What `work` answers, or, when it answered with an order, what running the
/// order in the calling loop's place answers.
async fn ordered<C: Conversation + ?Sized>(
    conversation: &C,
    work: ToolFuture<'_>,
    lent: Lent<'_>,
) -> ToolOutput {
    let mut output = work.await;
    let Some(order) = output.take_order() else {
        return output;
    };
    let tools: Vec<String> = if order.spawns() {
        let offered = conversation.offered();
        offered.iter().map(|spec| spec.name.to_owned()).collect()
    } else {
        Vec::new()
    };
    let caller = Caller {
        me: lent.me,
        tools: &tools,
        history: lent.history,
    };
    order.run(caller).await
}

/// One call between its start and its end, which comes once: when the call
/// answers, or `interrupted` when the guard is dropped first.
struct Open<'a, O: Observe<F> + ?Sized, F> {
    observer: &'a O,
    call: &'a Call,
    at: &'a CallRef,
    mark: Option<&'a Mark>,
    span: Span,
    started: Instant,
    /// What the observer keeps of the call; taken when the call ends, so it
    /// ends once.
    kept: Option<O::Call>,
}

impl<'a, O: Observe<F> + ?Sized, F> Open<'a, O, F> {
    /// Tells `observer` that `call`, at `at`, starts.
    fn start(observer: &'a O, call: &'a Call, at: &'a CallRef, mark: Option<&'a Mark>) -> Self {
        let (kept, span) = observer.call_started(call);
        Self {
            observer,
            call,
            at,
            mark,
            span,
            started: Instant::now(),
            kept: Some(kept),
        }
    }

    /// Ends the call with what it answered, and hands that back as the
    /// observer left it.
    fn answered(mut self, mut output: ToolOutput) -> ToolOutput {
        self.end(Some(&mut output));
        output
    }

    /// Ends the call, unless it already ended: `output` is what it
    /// answered, none when it never did.
    fn end(&mut self, output: Option<&mut ToolOutput>) {
        if let Some(kept) = self.kept.take() {
            let end = CallEnd {
                call: self.call,
                at: self.at,
                mark: self.mark,
                span: &self.span,
                duration: self.started.elapsed(),
                output,
            };
            self.observer.call_ended(kept, end);
        }
    }
}

impl<O: Observe<F> + ?Sized, F> Drop for Open<'_, O, F> {
    fn drop(&mut self) {
        self.end(None);
    }
}
