//! Recording assistant steps and handling answer steps without calls.

use crate::conversation::Conversation;
use crate::extension::{Answer, Extension};
use crate::step::{Ending, Step};
use guffbolt_ai::Message;

use super::event_wait::{self, Next};
use super::mark::take_final_input;
use super::{DriveState, harness_text, taken};

/// Keeps what the model said and called, scrubbed by the embedder, then the
/// results of its calls.
pub(super) fn remember<C: Conversation + ?Sized>(
    conversation: &mut C,
    step: Step,
    results: Vec<Message>,
) {
    let Step {
        mut text,
        mut calls,
        replay,
        ..
    } = step;
    conversation.scrub(&mut text, &mut calls);
    let transcript = conversation.transcript();
    transcript.push(Message::Assistant {
        text,
        calls,
        replay,
    });
    transcript.extend(results);
}

/// Keeps an answer step whose text and calls were already scrubbed, returning
/// the saved text.
fn push_scrubbed<C: Conversation + ?Sized>(conversation: &mut C, step: Step) -> String {
    let Step {
        text,
        calls,
        replay,
        ..
    } = step;
    let saved = text.clone();
    conversation.transcript().push(Message::Assistant {
        text,
        calls,
        replay,
    });
    saved
}

/// Deals with step `number`, which asked for no call: an answer, unless it is
/// the silence of a model that said nothing.
pub(super) async fn answered<C, E>(
    conversation: &mut C,
    extension: &mut E,
    mut step: Step,
    number: u64,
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
    // Always scrub once before `extension.on_answer` so extensions never see
    // unscrubbed secrets regardless of whether background work is active.
    conversation.scrub(&mut step.text, &mut step.calls);
    let (said, pending_step) = if conversation.has_active_background_work() {
        let said = push_scrubbed(conversation, step);
        state.completed();
        match event_wait::wait_for_event(conversation, state, number).await {
            Next::Done => (said, None),
            other => return other,
        }
    } else {
        (step.text.clone(), Some(step))
    };
    match extension.on_answer(conversation, &said).await {
        Answer::Accept => {}
        Answer::End(ending) => return Next::End(ending),
        Answer::Continue(why) => {
            if let Some(step) = pending_step {
                push_scrubbed(conversation, step);
                state.completed();
            }
            conversation
                .transcript()
                .push(Message::user(harness_text(&why)));
            return Next::Again;
        }
    }
    if let Some(step) = pending_step {
        push_scrubbed(conversation, step);
        state.completed();
    }
    if !said.trim().is_empty() {
        state.answers.push(said);
    }
    if take_final_input(conversation, state).await {
        taken(number, true);
        return Next::Again;
    }
    Next::Done
}
