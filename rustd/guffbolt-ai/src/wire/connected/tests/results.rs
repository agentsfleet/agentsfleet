//! A call's result goes back under the call it answers on every wire, whether
//! the provider named the call or left the wire library to.

use std::collections::VecDeque;

use super::*;
use crate::{Call, ToolSpec};
use serde_json::{Value, json};

/// The tool every turn here calls.
const TOOL: &str = "lookup";
/// What the tool answered.
const OUTPUT: &str = "forty-two";
/// What the wire library writes for a call it finds no result for.
const PLACEHOLDER: &str = "No result provided";
const EVENTS: &str = "text/event-stream";
const RECORDS: &str = "application/x-ndjson";

/// A provider answering each send with the next of its replies, and
/// recording the body of each request.
struct Scripted {
    kind: &'static str,
    replies: Mutex<VecDeque<String>>,
    bodies: Mutex<Vec<String>>,
}

impl Sender for Scripted {
    fn send(&self, request: http::Request<Bytes>) -> Sent {
        self.bodies
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(request.body()).into_owned());
        let reply = self.replies.lock().unwrap().pop_front().unwrap_or_default();
        let kind = self.kind;
        Box::pin(async move {
            Ok(http::Response::builder()
                .header(http::header::CONTENT_TYPE, kind)
                .body(stream::once(async move { Ok(Bytes::from(reply)) }).boxed())
                .unwrap())
        })
    }
}

/// `events` as one server-sent stream.
fn sse(events: &[Value]) -> String {
    let events: Vec<_> = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    events.concat()
}

/// The request that carries a call's result back, as `api` sends it. The
/// provider streams `called`, a turn that calls [`TOOL`] once and stops
/// normally; the call is answered [`OUTPUT`]; the next request's body is
/// what this returns.
async fn answering(api: Api, kind: &'static str, called: String, done: String) -> String {
    let provider = Arc::new(Scripted {
        kind,
        replies: Mutex::new(VecDeque::from([called, done])),
        bodies: Mutex::default(),
    });
    let route = Route::new(api, "https://provider.example/v1", None, 256, 8192).unwrap();
    let model = Connected::new(route, MODEL, KEY, Arc::clone(&provider));
    let parameters = json!({"type": "object", "properties": {"x": {"type": "integer"}}});
    let tools = [ToolSpec {
        name: TOOL,
        description: "looks a value up",
        parameters: &parameters,
    }];
    let mut messages = vec![Message::user("look the value up")];
    let asked = Request {
        tools: &tools,
        ..request(&messages)
    };
    let chunks: Vec<_> = model.stream(asked).collect().await;
    let mut calls = Vec::new();
    let mut ended = None;
    for chunk in chunks {
        match chunk.unwrap() {
            Chunk::Call(call) => calls.push(call),
            Chunk::End(end) => ended = Some(end),
            Chunk::Text { .. } | Chunk::Usage(_) => {}
        }
    }
    let end = ended.unwrap();
    assert!(!end.cut, "the turn stopped normally");
    assert_eq!(calls.len(), 1, "{calls:?}");
    let id = calls.first().unwrap().id.clone();
    messages.push(Message::Assistant {
        text: String::new(),
        calls,
        replay: end.replay,
    });
    messages.push(Message::tool_result(id, OUTPUT));
    let asked = Request {
        tools: &tools,
        ..request(&messages)
    };
    let chunks: Vec<_> = model.stream(asked).collect().await;
    assert!(chunks.iter().all(Result::is_ok), "{chunks:?}");
    let bodies = provider.bodies.lock().unwrap();
    assert_eq!(bodies.len(), 2, "one request a turn");
    bodies.last().cloned().unwrap()
}

/// A native Ollama turn: `message`, then the record that ends it.
fn ollama(message: &Value) -> String {
    let said = json!({"model": MODEL, "done": false, "message": message});
    let done = json!({"model": MODEL, "done": true, "done_reason": "stop",
        "prompt_eval_count": 3, "eval_count": 2,
        "message": {"role": "assistant", "content": ""}});
    format!("{said}\n{done}\n")
}

/// A native Gemini turn of `parts`.
fn gemini(parts: &Value) -> String {
    sse(&[
        json!({"candidates": [{"content": {"role": "model", "parts": parts},
        "finishReason": "STOP"}],
        "usageMetadata": {"promptTokenCount": 3, "candidatesTokenCount": 2}}),
    ])
}

/// A chat-completions turn of `delta`, stopped for `reason`.
fn chat(delta: &Value, reason: &str) -> String {
    let turn = json!({"id": "turn", "choices": [{"index": 0, "delta": delta,
        "finish_reason": reason}]});
    format!("{}data: [DONE]\n\n", sse(&[turn]))
}

/// A Responses turn whose output is `item`.
fn responses(item: &Value) -> String {
    sse(
        &[json!({"type": "response.completed", "response": {"id": "r",
        "status": "completed", "output": [item],
        "usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5}}})],
    )
}

/// A Messages turn of one content `block`, filled by `delta` and stopped for
/// `reason`.
fn messages(block: &Value, delta: &Value, reason: &str) -> String {
    sse(&[
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message",
            "role": "assistant", "model": MODEL, "content": [], "stop_reason": null,
            "stop_sequence": null, "usage": {"input_tokens": 3, "output_tokens": 0}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": block}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": reason,
            "stop_sequence": null}, "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ])
}

/// Asserts the request `body` carries [`OUTPUT`] in the result at `path`,
/// and the wire library's placeholder nowhere.
fn assert_answered(api: Api, body: &str, path: &str) {
    let sent: Value = serde_json::from_str(body).unwrap();
    let result = sent.pointer(path).map_or_default(Value::to_string);
    assert!(result.contains(OUTPUT), "{api:?} result {result} in {body}");
    assert!(!body.contains(PLACEHOLDER), "{api:?}: {body}");
}

// Value: a native Ollama call has no id of its own, so the wire library
// issues one. The tool's output must still reach the model as that call's
// result, never the placeholder for a call nothing answered.
#[tokio::test]
async fn a_call_the_ollama_wire_gave_no_id_gets_its_result_back() {
    let call = json!({"function": {"name": TOOL, "arguments": {"x": 1}}});
    let called = json!({"role": "assistant", "content": "", "tool_calls": [call]});

    let body = answering(
        Api::Ollama,
        RECORDS,
        ollama(&called),
        ollama(&json!({"role": "assistant", "content": "ok"})),
    )
    .await;

    assert_answered(Api::Ollama, &body, "/messages/3");
}

#[tokio::test]
async fn a_call_the_gemini_wire_gave_no_id_gets_its_result_back() {
    let body = answering(
        Api::Gemini,
        EVENTS,
        gemini(&json!([{"functionCall": {"name": TOOL, "args": {"x": 1}}}])),
        gemini(&json!([{"text": "ok"}])),
    )
    .await;

    assert_answered(Api::Gemini, &body, "/contents/2/parts/0/functionResponse");
}

// Value: a call its provider named is answered under that name, on each wire
// whose calls carry one.
#[tokio::test]
async fn a_call_its_provider_named_gets_its_result_back() {
    let call = json!({"index": 0, "id": "call_1", "type": "function",
        "function": {"name": TOOL, "arguments": "{\"x\":1}"}});
    let chat = answering(
        Api::Chat,
        EVENTS,
        chat(&json!({"tool_calls": [call]}), "tool_calls"),
        chat(&json!({"content": "ok"}), "stop"),
    )
    .await;
    assert_answered(Api::Chat, &chat, "/messages/3");

    let responses = answering(
        Api::Responses,
        EVENTS,
        responses(
            &json!({"type": "function_call", "id": "fc_1", "call_id": "call_1",
            "name": TOOL, "arguments": "{\"x\":1}", "status": "completed"}),
        ),
        responses(&json!({"type": "message", "role": "assistant", "id": "m",
            "content": [{"type": "output_text", "text": "ok", "annotations": []}]})),
    )
    .await;
    assert_answered(Api::Responses, &responses, "/input/2");

    let messages = answering(
        Api::Messages,
        EVENTS,
        messages(
            &json!({"type": "tool_use", "id": "toolu_1", "name": TOOL, "input": {}}),
            &json!({"type": "input_json_delta", "partial_json": "{\"x\":1}"}),
            "tool_use",
        ),
        messages(
            &json!({"type": "text", "text": ""}),
            &json!({"type": "text_delta", "text": "ok"}),
            "end_turn",
        ),
    )
    .await;
    assert_answered(Api::Messages, &messages, "/messages/2/content/0");
}

/// Each tool's name and output in a native Ollama request, in order.
fn tool_results(body: &str) -> Vec<String> {
    let body: Value = serde_json::from_str(body).unwrap();
    let messages = body.pointer("/messages").and_then(Value::as_array).unwrap();
    let results = messages
        .iter()
        .filter(|message| message.get("role") == Some(&json!("tool")));
    let text = |message: &Value, key| message.get(key).and_then(Value::as_str).map(str::to_owned);
    results
        .map(|message| [text(message, "tool_name"), text(message, "content")])
        .map(|parts| parts.map(Option::unwrap_or_default).join(": "))
        .collect()
}

// Value: a model this crate did not write may give two calls one id, or none.
// Each still reads its own result, under its own tool.
#[tokio::test]
async fn two_calls_sharing_an_id_each_get_their_own_result() {
    let done = ollama(&json!({"role": "assistant", "content": "ok"}));
    for id in ["same", ""] {
        let provider = Arc::new(Scripted {
            kind: RECORDS,
            replies: Mutex::new(VecDeque::from([done.clone()])),
            bodies: Mutex::default(),
        });
        let route =
            Route::new(Api::Ollama, "https://provider.example/v1", None, 256, 8192).unwrap();
        let model = Connected::new(route, MODEL, KEY, Arc::clone(&provider));
        let parameters = json!({"type": "object"});
        let tools = ["first", "second"].map(|name| ToolSpec {
            name,
            description: "looks a value up",
            parameters: &parameters,
        });
        let calls = ["first", "second"].map(|name| Call {
            id: id.to_owned(),
            name: name.to_owned(),
            arguments: json!({}),
        });
        let messages = [
            Message::user("look both up"),
            Message::Assistant {
                text: String::new(),
                calls: calls.to_vec(),
                replay: crate::Replay::default(),
            },
            Message::tool_result(id, "one"),
            Message::tool_result(id, "two"),
        ];

        let asked = Request {
            tools: &tools,
            ..request(&messages)
        };
        let chunks: Vec<_> = model.stream(asked).collect().await;

        assert!(chunks.iter().all(Result::is_ok), "{chunks:?}");
        let body = provider.bodies.lock().unwrap().concat();
        let results = tool_results(&body);
        assert_eq!(results, ["first: one", "second: two"], "id {id:?}: {body}");
    }
}
