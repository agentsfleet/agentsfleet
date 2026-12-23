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
