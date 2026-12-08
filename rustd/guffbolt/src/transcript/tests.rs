//! The transcript joins input so no provider sees two user messages in a
//! row, and knows where the current group began.

use guffbolt_ai::{Call, Message, Replay};

use super::Transcript;

fn said(text: &str) -> Message {
    Message::Assistant {
        text: text.to_owned(),
        calls: Vec::new(),
        replay: Replay::default(),
    }
}

#[test]
fn input_joins_a_waiting_user_message_and_opens_one_after_an_answer() {
    let mut transcript = Transcript::new(vec![Message::User("deploy the fix".to_owned())]);
    transcript.join("use staging".to_owned());
    transcript.push(said("Deployed to staging."));
    transcript.join("thanks".to_owned());
    assert_eq!(
        transcript.messages(),
        [
            Message::User("deploy the fix\n\nuse staging".to_owned()),
            said("Deployed to staging."),
            Message::User("thanks".to_owned()),
        ]
    );
}

#[test]
fn a_group_spans_what_arrived_since_it_began() {
    let mut opened = Transcript::new(vec![Message::User("deploy the fix".to_owned())]);
    assert!(opened.group().is_empty(), "the opening is no group's");
    opened.begin_group();
    opened.push(said("Deployed."));
    assert_eq!(opened.group(), [said("Deployed.")]);

    let resumed = Transcript::resumed(vec![Message::User("resume".to_owned()), said("Done.")]);
    assert_eq!(
        resumed.group().len(),
        2,
        "a resumed history is all one group"
    );
}

#[test]
fn a_late_answer_stays_with_its_call_without_expanding_the_current_group() {
    let asking = Message::Assistant {
        text: String::new(),
        calls: vec![Call {
            id: "ask".to_owned(),
            name: "ask_user".to_owned(),
            arguments: serde_json::json!({"question": "Which title?"}),
        }],
        replay: Replay::default(),
    };
    let followup = Message::User("Keep the formatting".to_owned());
    let current = said("I kept the punctuation.");
    let mut transcript = Transcript::new(vec![asking.clone(), followup.clone()]);
    transcript.push(current.clone());
    transcript.answer_call("ask".to_owned(), "Research: notes".to_owned());
    assert_eq!(
        transcript.messages(),
        [
            asking,
            Message::ToolResult {
                call_id: "ask".to_owned(),
                output: "Research: notes".to_owned(),
                image: None,
            },
            followup,
            current.clone(),
        ]
    );
    assert_eq!(transcript.group(), [current]);
}

#[test]
fn a_result_for_an_unavailable_call_is_retained_in_the_current_group() {
    let mut transcript = Transcript::new(vec![Message::User("Resume".to_owned())]);
    transcript.answer_call("missing".to_owned(), "Research: notes".to_owned());
    assert_eq!(
        transcript.group(),
        [Message::ToolResult {
            call_id: "missing".to_owned(),
            output: "Research: notes".to_owned(),
            image: None,
        }]
    );
}
