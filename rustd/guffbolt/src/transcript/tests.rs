//! The transcript joins input so no provider sees two user messages in a
//! row, and knows where the current group began.

use guffbolt_ai::{Call, Media, MediaType, Message, Part, Replay};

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
    let mut transcript = Transcript::new(vec![Message::user("deploy the fix")]);
    transcript.join("use staging".to_owned());
    transcript.push(said("Deployed to staging."));
    transcript.join("thanks".to_owned());
    assert_eq!(
        transcript.messages(),
        [
            Message::user("deploy the fix\n\nuse staging"),
            said("Deployed to staging."),
            Message::user("thanks"),
        ]
    );

    let picture = Media::new(MediaType::Png, b"\x89PNG".as_slice().into());
    let mut media_only = Transcript::new(vec![Message::user_parts(vec![Part::media(
        picture.clone(),
    )])]);
    media_only.join("caption".to_owned());
    assert_eq!(
        media_only.messages(),
        [Message::user_parts(vec![
            Part::media(picture),
            Part::text("caption")
        ])]
    );
}

#[test]
fn a_group_spans_what_arrived_since_it_began() {
    let mut opened = Transcript::new(vec![Message::user("deploy the fix")]);
    assert!(opened.group().is_empty(), "the opening is no group's");
    opened.begin_group();
    opened.push(said("Deployed."));
    assert_eq!(opened.group(), [said("Deployed.")]);

    let resumed = Transcript::resumed(vec![Message::user("resume"), said("Done.")]);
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
    let followup = Message::user("Keep the formatting");
    let current = said("I kept the punctuation.");
    let mut transcript = Transcript::new(vec![asking.clone(), followup.clone()]);
    transcript.push(current.clone());
    transcript.answer_call("ask".to_owned(), "Research: notes".to_owned(), 0);
    assert_eq!(
        transcript.messages(),
        [
            asking,
            Message::tool_result("ask", "Research: notes"),
            followup,
            current.clone(),
        ]
    );
    assert_eq!(transcript.group(), [current]);
}

#[test]
fn a_result_for_an_unavailable_call_is_retained_in_the_current_group() {
    let mut transcript = Transcript::new(vec![Message::user("Resume")]);
    transcript.answer_call("missing".to_owned(), "Research: notes".to_owned(), 0);
    assert_eq!(
        transcript.group(),
        [Message::tool_result("missing", "Research: notes")]
    );
}

/// A step may write one id for two calls. Its results answer them in order,
/// so a late answer goes in at its own call's place, not after the others.
#[test]
fn a_late_answer_takes_its_calls_place_among_results_that_share_its_id() {
    let call = |name: &str| Call {
        id: "same".to_owned(),
        name: name.to_owned(),
        arguments: serde_json::Value::Null,
    };
    let result = |output: &str| Message::tool_result("same", output);
    for (names, before, expected) in [
        (["ask_user", "grep"], 0, ["the answer", "the lines"]),
        (["grep", "ask_user"], 1, ["the lines", "the answer"]),
    ] {
        let step = Message::Assistant {
            text: String::new(),
            calls: names.map(call).to_vec(),
            replay: Replay::default(),
        };
        let mut transcript = Transcript::new(vec![step, result("the lines")]);

        transcript.answer_call("same".to_owned(), "the answer".to_owned(), before);

        let results = transcript.messages().get(1..).unwrap_or_default();
        assert_eq!(results, expected.map(result), "{names:?}");
    }
}
