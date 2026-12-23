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

// Value: the wire library records a turn whose provider gave no reason for
// stopping as failed, and leaves that turn and the results answering it out
// of the next request. A call from it must not run: nothing would carry its
// result back.
#[tokio::test]
async fn a_turn_whose_provider_names_no_reason_for_stopping_is_cut() {
    let chunks = called(None).await;

    assert_eq!(calls(&chunks), ["lookup"], "{chunks:?}");
    assert_eq!(cut(&chunks), Some(true), "{chunks:?}");
}

#[tokio::test]
async fn a_turn_that_stopped_normally_is_not_cut() {
    let chunks = called(Some("stop")).await;

    assert_eq!(calls(&chunks), ["lookup"], "{chunks:?}");
    assert_eq!(cut(&chunks), Some(false), "{chunks:?}");
}

// Value: a call of a turn stopped at its output limit, or for a reason not
// known to be a normal stop, may be missing its end.
#[tokio::test]
async fn a_turn_stopped_at_its_output_limit_or_for_an_unknown_reason_is_cut() {
    for reason in ["length", "unload"] {
        let chunks = called(Some(reason)).await;

        assert_eq!(cut(&chunks), Some(true), "{reason}: {chunks:?}");
    }
}

// Value: a turn can stop to call tools with one call unfinished. The wire
// library leaves that turn and every result answering it out of the next
// request, so the call that did finish must not run: the model would not see
// that it did, and could ask for it again.
#[tokio::test]
async fn a_turn_that_left_a_call_unfinished_is_cut_though_another_finished() {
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

    assert_eq!(cut(&chunks), Some(true), "{chunks:?}");
}
