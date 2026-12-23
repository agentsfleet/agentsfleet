//! One step asks at most one question for the person.

use crate::step::{Ending, Waiting};
use crate::{DriveState, Plain};
use guffbolt_ai::Message;
use serde_json::Value;

use super::drive;
use super::fixture::Scripted;
use super::script::{TOOL, asking, naming};

/// The question the scripted run asks.
const QUESTION: &str = "Ship to prod?";

/// The run waits on call `call_id`, which asked `question`.
fn waiting_on(call_id: &str, question: &str) -> Waiting {
    Waiting {
        call_id: call_id.to_owned(),
        question: question.to_owned(),
    }
}

/// What call `call_id` answered with `output`.
fn result_of(call_id: &str, output: &str) -> Message {
    Message::tool_result(call_id, output)
}

#[tokio::test]
async fn a_second_question_in_one_step_is_refused() {
    let mut run = Scripted::new([naming([asking(QUESTION), asking("Tag the release?")])]);
    let mut state = DriveState::default();

    let ending = drive(&mut run, &mut Plain, &mut state).await;

    let waiting = waiting_on("call-1-0", QUESTION);
    assert!(
        matches!(&ending, Ending::Waiting(on) if *on == waiting),
        "the first question is the one the run waits on: {ending:?}"
    );
    let refused = "[question_pending] another call of this step already asked the person a \
                   question; ask this one after the answer arrives";
    assert_eq!(
        run.messages().last(),
        Some(&result_of("call-1-1", refused)),
        "the second question reads why it was not asked"
    );
    assert_eq!(
        run.results(),
        1,
        "the first has no result until it is answered"
    );
    assert_eq!(state.waiting(), Some(&waiting));
    assert_eq!(run.sent().len(), 1, "no model call follows a question");
}

/// A stop that lands in a later call of the step that asked keeps the
/// question, as a stop during the wait for its answer does: the person was
/// never asked it, and the answer still has a call to go to.
#[tokio::test]
async fn a_stop_in_a_later_call_keeps_the_question_its_step_asked() {
    let mut run = Scripted::new([naming([
        asking(QUESTION),
        (TOOL, Value::Null),
        (TOOL, Value::Null),
    ])]);
    run.stop_after_calls = Some(2);
    let mut state = DriveState::default();

    let ending = drive(&mut run, &mut Plain, &mut state).await;

    assert!(matches!(ending, Ending::Stopped), "{ending:?}");
    let waiting = waiting_on("call-1-0", QUESTION);
    assert_eq!(state.waiting(), Some(&waiting));
    assert_eq!(
        state.resume(&mut run.transcript, "Yes"),
        Some(waiting),
        "the answer reaches the call that asked"
    );
    assert_eq!(run.results(), 2, "beside the one call that answered");
}

/// The answer lands between the results of the calls around the one that
/// asked, by a loop saved and read back too: two calls may share an id, and
/// only their order tells whose result is whose.
#[tokio::test]
async fn an_answer_lands_between_the_results_of_the_calls_around_its_own()
-> Result<(), serde_json::Error> {
    let mut run = Scripted::new([naming([
        (TOOL, Value::Null),
        asking(QUESTION),
        (TOOL, Value::Null),
    ])]);
    let mut state = DriveState::default();
    drive(&mut run, &mut Plain, &mut state).await;
    let saved = serde_json::to_string(&state)?;
    let mut state: DriveState = serde_json::from_str(&saved)?;

    state.resume(&mut run.transcript, "Yes");

    let answered: Vec<&str> = run
        .messages()
        .iter()
        .filter_map(|message| match message {
            Message::ToolResult { call_id, .. } => Some(call_id.as_str()),
            _other => None,
        })
        .collect();
    assert_eq!(answered, ["call-1-0", "call-1-1", "call-1-2"]);
    Ok(())
}
