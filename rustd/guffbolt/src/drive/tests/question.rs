//! One step asks at most one question for the person.

use crate::step::{Ending, Waiting};
use crate::{DriveState, Plain};
use guffbolt_ai::Message;

use super::drive;
use super::fixture::Scripted;
use super::script::{asking, naming};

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
