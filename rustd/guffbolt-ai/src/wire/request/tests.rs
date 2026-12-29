#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use crate::{Call, Message, Replay, Request, ToolSpec};
use rig_core::completion::CompletionRequest;
use rig_core::message::{
    AssistantContent, AssistantMessage, Message as RigMessage, ToolName, UserContent,
};
use serde_json::json;

use super::{Route, Wire, request};
use crate::Inputs;

/// The model every turn here names.
const MODEL: &str = "model-1";
/// The conversation cache key every request here carries.
const CACHE_KEY: &str = "01924f4e-0000-7000-8000-00000000fee7";
/// The system prompt every turn here carries.
const INSTRUCTIONS: &str = "Read the run.";
/// The question the conversation opens with.
const QUESTION: &str = "why did the build fail?";
/// What the model said before its call.
const PREAMBLE: &str = "Checking the log.";
/// The call the conversation's assistant turn made.
pub(super) const CALL_ID: &str = "call-1";
/// The tool it called.
const TOOL: &str = "update_plan";
/// What that call returned.
pub(super) const OUTPUT: &str = "4";
/// What the loop said after the result.
const FOLLOW_UP: &str = "Answer now.";
/// The reasoning a provider asked to have back.
const THOUGHT: &str = "the log names a missing file";

/// An assistant turn that said `text`, made `calls` and reasoned `replay`.
fn said(text: &str, calls: Vec<Call>, replay: Replay) -> Message {
    Message::Assistant {
        text: text.to_owned(),
        calls,
        replay,
    }
}

/// The plan tool, called under [`CALL_ID`].
fn plan_call() -> Call {
    Call {
        id: CALL_ID.to_owned(),
        name: TOOL.to_owned(),
        arguments: json!({"expression": "2+2"}),
    }
}

/// A conversation with every message kind: a question, a turn that said
/// something and called a tool, the call's result, and a user message after
/// it.
pub(super) fn conversation() -> Vec<Message> {
    vec![
        Message::user(QUESTION),
        said(PREAMBLE, vec![plan_call()], Replay::default()),
        Message::tool_result(CALL_ID, OUTPUT),
        Message::user(FOLLOW_UP),
    ]
}

/// `wire` on a default test route.
pub(super) fn route_for(wire: Wire, dialect: Option<&str>) -> Route {
    Route::new(wire, "https://api.example/v1", dialect, 4096, 128_000).unwrap()
}

/// `messages` over `wire`, offering `tools`, as rig sends it.
pub(super) fn built(wire: Wire, messages: &[Message], tools: &[ToolSpec<'_>]) -> CompletionRequest {
    let route = route_for(wire, None);
    let turn = Request {
        model: MODEL,
        instructions: INSTRUCTIONS,
        messages,
        tools,
        cache_key: CACHE_KEY,
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };
    request(&route, Inputs::ALL, &turn).unwrap()
}

/// The text `content` holds, when it is text.
fn user_text(content: &UserContent) -> Option<&str> {
    match content {
        UserContent::Text(text) => Some(&text.text),
        _ => None,
    }
}

#[test]
fn should_lead_with_the_instructions_and_answer_each_call_under_its_tool() {
    let messages = conversation();

    let sent = built(Wire::Chat, &messages, &[]);

    assert_eq!(sent.model.as_deref(), Some(MODEL));
    assert_eq!(sent.system_instructions(), Some(INSTRUCTIONS));
    let [
        _,
        RigMessage::User { content: asked },
        RigMessage::Assistant(turn),
        RigMessage::User { content: answered },
    ] = sent
        .chat_history
        .iter()
        .map(AsRef::as_ref)
        .collect::<Vec<_>>()
        .as_slice()
    else {
        panic!("system, question, turn, answer: {:?}", sent.chat_history);
    };
    assert_eq!(
        asked.iter().filter_map(user_text).collect::<Vec<_>>(),
        [QUESTION]
    );
    let [
        AssistantContent::Text(text),
        AssistantContent::ToolCall(call),
    ] = turn.content.as_slice()
    else {
        panic!("its text, then its call: {turn:?}");
    };
    assert_eq!(
        (text.text.as_str(), call.id.wire().as_ref()),
        (PREAMBLE, CALL_ID)
    );
    let [UserContent::ToolResult(result), UserContent::Text(after)] = answered.as_slice() else {
        panic!("the result and the message after it, as one user turn: {answered:?}");
    };
    assert_eq!(result.call.wire(), CALL_ID);
    assert_eq!(result.name.as_str(), TOOL, "the tool its call named");
    assert_eq!(after.text, FOLLOW_UP);
}

#[test]
fn should_hand_the_replay_back_ahead_of_the_turns_text() {
    let reasoned = AssistantMessage::new(vec![AssistantContent::reasoning(THOUGHT)]);
    let replay = Replay::new(serde_json::to_value(reasoned).unwrap());
    let messages = [Message::user(QUESTION), said(PREAMBLE, Vec::new(), replay)];

    let sent = built(Wire::Messages, &messages, &[]);

    let Some(RigMessage::Assistant(turn)) = sent.chat_history.last().map(AsRef::as_ref) else {
        panic!("the turn ends the history: {:?}", sent.chat_history);
    };
    assert!(
        matches!(
            turn.content.as_slice(),
            [AssistantContent::Reasoning(_), AssistantContent::Text(_)]
        ),
        "{turn:?}"
    );
}

#[test]
fn should_drop_an_assistant_turn_with_nothing_in_it() {
    let messages = [
        Message::user(QUESTION),
        said("", Vec::new(), Replay::default()),
        Message::user(FOLLOW_UP),
    ];

    let sent = built(Wire::Chat, &messages, &[]);

    assert!(
        !sent
            .chat_history
            .iter()
            .any(|message| matches!(message.as_ref(), RigMessage::Assistant(_))),
        "{:?}",
        sent.chat_history
    );
}

#[test]
fn should_refuse_a_result_that_answers_no_call() {
    let messages = [
        Message::user(QUESTION),
        Message::tool_result("call-nobody-made", OUTPUT),
    ];
    let turn = Request {
        model: MODEL,
        instructions: INSTRUCTIONS,
        messages: &messages,
        tools: &[],
        cache_key: CACHE_KEY,
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let refused = request(&route_for(Wire::Chat, None), Inputs::ALL, &turn).unwrap_err();

    assert!(
        refused.to_string().contains("call-nobody-made"),
        "{refused}"
    );
    assert!(refused.is_unsendable());
}

#[test]
fn should_offer_each_function_as_its_spec_describes_it() {
    let parameters = json!({"type": "object"});
    let tools = [ToolSpec {
        name: TOOL,
        description: TOOL,
        parameters: &parameters,
    }];

    let sent = built(Wire::Responses, &conversation(), &tools);

    let [offered] = sent.tools.as_slice() else {
        panic!("one function: {:?}", sent.tools);
    };
    assert_eq!(
        (offered.name.as_str(), &offered.parameters),
        (TOOL, &parameters)
    );
}

#[test]
fn every_wire_offers_web_search_as_a_function() {
    let parameters =
        json!({"type":"object","properties":{"query":{"type":"string"}},"required":["query"]});
    let spec = ToolSpec {
        name: "web_search",
        description: "Search the web",
        parameters: &parameters,
    };
    for wire in [
        Wire::Messages,
        Wire::Responses,
        Wire::Chat,
        Wire::Gemini,
        Wire::Ollama,
    ] {
        let sent = built(wire, &conversation(), std::slice::from_ref(&spec));
        let [offered] = sent.tools.as_slice() else {
            panic!("one function on {wire:?}")
        };
        assert_eq!(offered.name.as_str(), spec.name);
        assert_eq!(offered.parameters, parameters);
        assert!(
            sent.additional_params
                .as_ref()
                .and_then(|params| params.get("tools"))
                .is_none()
        );
    }
}

#[test]
fn should_refuse_a_call_that_names_no_tool() {
    let nameless = Call {
        name: String::new(),
        ..plan_call()
    };
    let messages = [
        Message::user(QUESTION),
        said(PREAMBLE, vec![nameless], Replay::default()),
    ];
    let turn = Request {
        model: MODEL,
        instructions: INSTRUCTIONS,
        messages: &messages,
        tools: &[],
        cache_key: CACHE_KEY,
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let refused = request(&route_for(Wire::Chat, None), Inputs::ALL, &turn).unwrap_err();

    let empty = ToolName::new(String::new()).unwrap_err();
    assert_eq!(
        refused.to_string(),
        crate::Error::unnamed(CALL_ID, empty).to_string()
    );
    assert!(refused.is_unsendable());
}

#[test]
fn should_refuse_to_offer_a_function_that_has_no_name() {
    let parameters = json!({"type": "object"});
    let tools = [ToolSpec {
        name: "",
        description: TOOL,
        parameters: &parameters,
    }];
    let messages = conversation();
    let turn = Request {
        model: MODEL,
        instructions: INSTRUCTIONS,
        messages: &messages,
        tools: &tools,
        cache_key: CACHE_KEY,
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let refused = request(&route_for(Wire::Responses, None), Inputs::ALL, &turn).unwrap_err();

    let empty = ToolName::new(String::new()).unwrap_err();
    assert_eq!(
        refused.to_string(),
        crate::Error::unnamed("", empty).to_string()
    );
    assert!(refused.is_unsendable());
}

#[test]
fn should_refuse_a_replay_it_cannot_read_rather_than_send_the_turn_without_it() {
    let messages = [
        Message::user(QUESTION),
        said(PREAMBLE, Vec::new(), Replay::new(json!("not a message"))),
    ];
    let turn = Request {
        model: MODEL,
        instructions: INSTRUCTIONS,
        messages: &messages,
        tools: &[],
        cache_key: CACHE_KEY,
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let refused = request(&route_for(Wire::Messages, None), Inputs::ALL, &turn).unwrap_err();

    assert!(!refused.is_invalid_request());
    assert!(refused.is_unsendable());
}

#[test]
fn should_hand_back_a_written_replay_exactly_as_rig_recorded_it() {
    let reasoned = AssistantMessage::new(vec![
        AssistantContent::reasoning(THOUGHT),
        AssistantContent::text(PREAMBLE),
    ]);
    let replay = Replay::new(serde_json::to_value(&reasoned).unwrap());
    let messages = [Message::user(QUESTION), said(PREAMBLE, Vec::new(), replay)];

    let sent = built(Wire::Messages, &messages, &[]);

    let Some(RigMessage::Assistant(turn)) = sent.chat_history.last().map(AsRef::as_ref) else {
        panic!("the turn ends the history: {:?}", sent.chat_history);
    };
    assert_eq!(
        turn.content, reasoned.content,
        "the record reads back whole"
    );
}

#[test]
fn should_omit_empty_prompt_cache_key_on_responses_wire() {
    let messages = [Message::user(QUESTION)];
    let turn = Request {
        model: MODEL,
        instructions: INSTRUCTIONS,
        messages: &messages,
        tools: &[],
        cache_key: "",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };

    let sent = request(&route_for(Wire::Responses, None), Inputs::ALL, &turn).unwrap();

    assert_eq!(sent.additional_params, None);
}
