//! How a turn's end reads the reason its provider gave for stopping, or its
//! silence about one.

use super::*;
use serde_json::{Value, json};

/// A daemon on the native Ollama API streaming `records`, one a line.
struct Records(Vec<Value>);

impl Sender for Records {
    fn send(&self, _: http::Request<Bytes>) -> Sent {
        let lines = self
            .0
            .clone()
            .into_iter()
            .map(|record| Ok(Bytes::from(format!("{record}\n"))));
        Box::pin(async move {
            Ok(http::Response::builder()
                .header(http::header::CONTENT_TYPE, "application/x-ndjson")
                .body(stream::iter(lines).boxed())
                .unwrap())
        })
    }
}

/// The chunks of a turn that called `lookup` and whose last record gave
/// `reason` for stopping, or left the field out.
async fn called(reason: Option<&str>) -> Vec<crate::Result<Chunk>> {
    let call = json!({"model": MODEL, "done": false, "message": {
        "role": "assistant", "content": "",
        "tool_calls": [{"function": {"name": "lookup", "arguments": {"x": 1}}}]}});
    let mut done = json!({"model": MODEL, "done": true, "prompt_eval_count": 3,
        "eval_count": 2, "message": {"role": "assistant", "content": ""}});
    if let (Some(reason), Some(fields)) = (reason, done.as_object_mut()) {
        fields.insert("done_reason".to_owned(), reason.into());
    }
    let route = Route::new(Api::Ollama, "http://daemon.example", None, 256, 8192).unwrap();
    let model = Connected::new(route, MODEL, KEY, Records(vec![call, done]));
    let messages = [Message::user("look up the result")];
    model.stream(request(&messages)).collect().await
}

/// Whether the turn ended cut; none for a turn that did not end.
fn cut(chunks: &[crate::Result<Chunk>]) -> Option<bool> {
    match chunks.last() {
        Some(Ok(Chunk::End(end))) => Some(end.cut),
        _ => None,
    }
}

fn calls(chunks: &[crate::Result<Chunk>]) -> Vec<&str> {
    chunks
        .iter()
        .filter_map(|chunk| match chunk {
            Ok(Chunk::Call(call)) => Some(call.name.as_str()),
            _ => None,
        })
        .collect()
}

/// Whether the turn failed after telling what it spent.
fn failed(chunks: &[crate::Result<Chunk>]) -> bool {
    matches!(chunks, [.., Ok(Chunk::Usage(_)), Err(_)])
}

// Value: the wire library records a turn that called a tool and ended for no
// known reason as failed, and leaves that turn and the results answering it out
// of the next request. It fails here too: run, its call's result would reach
// nobody, and answered as not run, the same request would go out again.
#[tokio::test]
async fn a_turn_that_called_and_ended_for_no_known_reason_fails() {
    for reason in [None, Some("unload")] {
        let chunks = called(reason).await;

        assert_eq!(calls(&chunks), ["lookup"], "{chunks:?}");
        assert!(failed(&chunks), "{reason:?}: {chunks:?}");
    }
}

#[tokio::test]
async fn a_turn_that_stopped_normally_is_not_cut() {
    let chunks = called(Some("stop")).await;

    assert_eq!(calls(&chunks), ["lookup"], "{chunks:?}");
    assert_eq!(cut(&chunks), Some(false), "{chunks:?}");
}

// Value: a call of a turn stopped at its output limit may be missing its end.
#[tokio::test]
async fn a_turn_stopped_at_its_output_limit_is_cut() {
    let chunks = called(Some("length")).await;

    assert_eq!(cut(&chunks), Some(true), "{chunks:?}");
}

// Value: a turn can stop to call tools with one call unfinished. The call that
// did finish must not run: the wire library leaves the turn out of the next
// request, so the model would not see that it ran, and could ask for it again.
#[tokio::test]
async fn a_turn_that_left_a_call_unfinished_fails_though_another_finished() {
    let opened = |index: u8, id: &str| {
        json!({"type": "content_block_start", "index": index, "content_block":
            {"type": "tool_use", "id": id, "name": "lookup", "input": {}}})
    };
    let argued = |index: u8, json: &str| {
        json!({"type": "content_block_delta", "index": index,
            "delta": {"type": "input_json_delta", "partial_json": json}})
    };
    let events = [
        json!({"type": "message_start", "message": {"id": "m", "type": "message",
            "role": "assistant", "model": MODEL, "content": [],
            "usage": {"input_tokens": 3, "output_tokens": 1}}}),
        opened(0, "call_1"),
        argued(0, "{\"x\":1}"),
        json!({"type": "content_block_stop", "index": 0}),
        opened(1, "call_2"),
        argued(1, "{\"x\":"),
        json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"},
            "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ];
    let route = Route::new(Api::Messages, "https://model.example/v1", None, 256, 8192).unwrap();
    let events = events.iter().map(Value::to_string).collect();
    let model = Connected::new(route, MODEL, KEY, events::Events(events));
    let messages = [Message::user("look up the result")];

    let chunks: Vec<_> = model.stream(request(&messages)).collect().await;

    assert!(failed(&chunks), "{chunks:?}");
}
