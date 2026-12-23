//! The loop itself: the order every step's steps run in, and what it tells
//! its observer as each one happens.

mod call;
mod event_wait;
mod mark;
mod parallel;
mod sample;
mod state;
mod underway;
pub use event_wait::RuntimeEvent;
#[cfg(feature = "tools")]
pub use event_wait::format_process_event;
pub use mark::{Input, Mark};
pub use parallel::{MAX_PARALLEL_READ_CALLS, is_read_only_parallel};
pub use state::DriveState;

use crate::agents::Me;
use crate::conversation::Conversation;
use crate::extension::{Answer, Budget, Extension};
use crate::observe::Observe as _;
use crate::step::{Ending, Step};
use crate::window::Fitted;
use guffbolt_ai::Message;

use self::event_wait::Next;
use self::mark::{take_final_input, take_input};
use self::sample::sample;
use self::underway::Underway;

/// What joins two answering steps' text in one [`Ending::Answered`].
pub const ANSWER_JOIN: &str = "\n\n";

/// Source line on a continuation or the first task delivered to a child.
pub const HARNESS_TAG: &str = "[Source: harness]";

/// The harness supplies these messages in the user role.
pub(crate) fn harness_text(body: &str) -> String {
    format!("{HARNESS_TAG}\n{body}")
}

/// Input reached the conversation before a model call.
const EVENT_INPUT_TAKEN: &str = "loop_input_taken";
/// The loop's budget ran out and it stopped.
const EVENT_BUDGET_SPENT: &str = "loop_budget_spent";
/// The loop ended.
const EVENT_ENDED: &str = "loop_ended";
/// Runs `conversation`'s steps, with `extension`'s additions, to their end.
///
/// The extension's budget bounds the whole loop: a loop it stops ends
/// [`Ending::Stopped`], and the extension hears of it. A call that asks the
/// person a question ends the loop [`Ending::Waiting`] once its step's other
/// calls ran and, for a root driven beside its children
/// ([`crate::agents::Children::beside`]), every child's turn ended with its
/// end recorded; a state still waiting ends it so again without a model
/// call. A stop or the budget that comes after the question, in a later call
/// of its step or in that wait, ends the loop stopped, the question kept:
/// nobody was asked it, so an embedder that saves such a run asks it then or
/// answers it itself ([`DriveState::waiting`]), before an unrelated message
/// can be taken for the answer.
/// Whatever ends the loop, its observer hears the ending once.
///
/// A stop or the budget that cuts a step's calls short keeps the step and
/// every result recorded before it. The budget drops the loop's future where
/// it is, so an embedder's or an extension's async hook may be dropped at any
/// of its awaits.
///
/// This is the run's root loop: the children its subagent calls start are
/// driven beside it by [`crate::agents::Children`].
pub async fn drive<C, E>(
    conversation: &mut C,
    extension: &mut E,
    state: &mut DriveState,
) -> Ending<C::Failure>
where
    C: Conversation + ?Sized,
    E: Extension<C>,
{
    drive_in(conversation, extension, state, Me::ROOT).await
}

/// [`drive`], as loop `me` of the run: the root, or a child's turn, whose
/// subagent calls act in its place.
pub(crate) async fn drive_in<C, E>(
    conversation: &mut C,
    extension: &mut E,
    state: &mut DriveState,
    me: Me,
) -> Ending<C::Failure>
where
    C: Conversation + ?Sized,
    E: Extension<C>,
{
    let mut begun = 0;
    let ending = if let Some(waiting) = state.waiting.clone() {
        Ending::Waiting(waiting)
    } else {
        let budget = extension.budget(conversation);
        let mut underway = Underway::default();
        let looped = Looped {
            begun: &mut begun,
            underway: &mut underway,
            me,
        };
        let ended = bounded(conversation, extension, state, looped, budget).await;
        ended.unwrap_or_else(|| {
            underway.settle(conversation, state);
            extension.budget_spent(conversation);
            let event = EVENT_BUDGET_SPENT;
            tracing::debug!(event);
            Ending::Stopped
        })
    };
    let (kind, event) = (ending.kind(), EVENT_ENDED);
    tracing::debug!(steps = begun, ending = kind, event);
    conversation.observer().loop_ended(begun, &ending);
    ending
}

/// Which loop runs, how many steps it began and the step whose calls run, so
/// a loop its budget cuts short still says how far it got and keeps it.
struct Looped<'a> {
    begun: &'a mut u64,
    underway: &'a mut Underway,
    me: Me,
}

/// Every step, under the extension's `budget`; `None` once it ran out, which
/// drops the steps where they were.
async fn bounded<C, E>(
    conversation: &mut C,
    extension: &mut E,
    state: &mut DriveState,
    looped: Looped<'_>,
    budget: Budget,
) -> Option<Ending<C::Failure>>
where
    C: Conversation + ?Sized,
    E: Extension<C>,
{
    let steps = steps(conversation, extension, state, looped);
    match budget {
        Budget::Unbounded => Some(steps.await),
        Budget::Spent => Some(Ending::Stopped),
        Budget::Within(limit) => tokio::time::timeout(limit, steps).await.ok(),
    }
}

/// Every step, in order, until one ends the loop. Each step notes the newest
/// input mark as it begins, and its calls carry it.
async fn steps<C: Conversation + ?Sized, E: Extension<C>>(
    conversation: &mut C,
    extension: &mut E,
    state: &mut DriveState,
    looped: Looped<'_>,
) -> Ending<C::Failure> {
    let Looped {
        begun,
        underway,
        me,
    } = looped;
    loop {
        *begun += 1;
        let number = *begun;
        if take_input(conversation, state).await {
            taken(number, false);
        }
        let mark = state.newest.clone();
        if let Some(ending) = extension.before_model(conversation, number, state).await {
            break ending;
        }
        let step = match asked(conversation, number).await {
            Ok(step) => step,
            Err(ending) => break ending,
        };
        if let Some(ending) = extension.after_step(conversation, &step) {
            break ending;
        }
        if step.calls.is_empty() {
            let answer = Answered { step, number };
            match answered(conversation, extension, answer, underway, state).await {
                Next::End(ending) => break ending,
                Next::Again => continue,
                Next::Done => break Ending::Answered(state.answers.join(ANSWER_JOIN)),
            }
        }
        let at = call::Place {
            step: state.completed_steps().saturating_add(1),
            mark: mark.as_ref(),
            me,
        };
        underway.run(conversation, step, at).await;
        // Settled before the stop is read, so a question asked before the
        // stop is kept as one asked before the wait for its answer is.
        let outcome = underway.settle(conversation, state);
        if let Some(ending) = acted(conversation, extension, outcome, me).await {
            break ending;
        }
    }
}

/// What the model answers call `number`, sent the window fitted for it, or
/// how the loop ends when it answers no step.
async fn asked<C: Conversation + ?Sized>(
    conversation: &mut C,
    number: u64,
) -> Result<Step, Ending<C::Failure>> {
    let window = match conversation.window().await {
        Fitted::Ready(window) => window,
        Fitted::Failed(failure) => return Err(Ending::Failed(failure)),
        Fitted::Stopped => return Err(Ending::Stopped),
    };
    conversation.transcript().begin_group();
    let read = sample(conversation, number, window).await;
    read.map_or(Err(Ending::Stopped), |step| step.map_err(Ending::Failed))
}

/// How a step's calls end the loop, if they do: stopped, waiting on the
/// question one asked, asleep on a timer one armed, or as the extension says.
async fn acted<C: Conversation + ?Sized, E: Extension<C>>(
    conversation: &mut C,
    extension: &mut E,
    outcome: call::CallsOutcome,
    me: Me,
) -> Option<Ending<C::Failure>> {
    if conversation.stop().is_cancelled() {
        return Some(Ending::Stopped);
    }
    if let Some(waiting) = outcome.asked {
        return Some(quieted(conversation, Ending::Waiting(waiting), me).await);
    }
    if let Some(sleeping) = outcome.sleeping {
        return Some(quieted(conversation, Ending::Sleeping(sleeping), me).await);
    }
    extension.after_group(conversation).await
}

/// Ends loop `me` with `ending` once the run's children are quiet
/// ([`crate::agents::quiet`]), so no child's turn is dropped while the run
/// waits or sleeps; stopped when the stop comes first.
async fn quieted<C: Conversation + ?Sized>(
    conversation: &C,
    ending: Ending<C::Failure>,
    me: Me,
) -> Ending<C::Failure> {
    tokio::select! {
        biased;
        () = conversation.stop().cancelled() => Ending::Stopped,
        () = crate::agents::quiet(me) => ending,
    }
}

/// Keeps what the model said and called, scrubbed by the embedder, then the
/// results of its calls; returns the scrubbed answer text.
fn remember<C: Conversation + ?Sized>(
    conversation: &mut C,
    step: Step,
    results: Vec<Message>,
) -> String {
    let Step {
        mut text,
        mut calls,
        replay,
        ..
    } = step;
    conversation.scrub(&mut text, &mut calls);
    let saved = text.clone();
    let transcript = conversation.transcript();
    transcript.push(Message::Assistant {
        text,
        calls,
        replay,
    });
    transcript.extend(results);
    saved
}

/// A step that asked for no call, and which step it was.
struct Answered {
    step: Step,
    number: u64,
}

/// Deals with a step that asked for no call: an answer, unless it is
/// the silence of a model that said nothing.
async fn answered<C, E>(
    conversation: &mut C,
    extension: &mut E,
    Answered { mut step, number }: Answered,
    underway: &mut Underway,
    state: &mut DriveState,
) -> Next<C::Failure>
where
    C: Conversation + ?Sized,
    E: Extension<C>,
{
    // An empty first step must not step a silent failure into an answer.
    if number == 1 && step.text.trim().is_empty() {
        return Next::End(Ending::Failed(conversation.silent(step.cut)));
    }
    let said = if conversation.has_active_background_work() {
        let said = remember(conversation, step, Vec::new());
        state.completed();
        match event_wait::wait_for_event(conversation, state, number).await {
            Next::Done => said,
            other => return other,
        }
    } else {
        conversation.scrub(&mut step.text, &mut step.calls);
        let said = step.text.clone();
        underway.hold(step);
        said
    };
    match extension.on_answer(conversation, &said).await {
        Answer::Accept => {}
        Answer::End(ending) => {
            underway.forget();
            return Next::End(ending);
        }
        Answer::Continue(why) => {
            underway.settle(conversation, state);
            conversation
                .transcript()
                .push(Message::user(harness_text(&why)));
            return Next::Again;
        }
    }
    underway.settle(conversation, state);
    if !said.trim().is_empty() {
        state.answers.push(said);
    }
    if take_final_input(conversation, state).await {
        taken(number, true);
        return Next::Again;
    }
    Next::Done
}

/// Records that input reached the conversation before step `step`'s call, or
/// after its answer.
fn taken(step: u64, after_answer: bool) {
    let event = EVENT_INPUT_TAKEN;
    tracing::debug!(step, after_answer, event);
}

#[cfg(test)]
mod tests;
