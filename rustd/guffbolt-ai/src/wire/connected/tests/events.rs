//! Optional observation and provider events that interrupt or extend a turn.

use super::*;
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn a_silent_runtime_call_records_deadline_and_cancellation_once() {
    let (turns, _physical, recorder) = turns_with_stream(200, Generation::Silent);
    let turns = turns
        .with_timeouts(crate::wire::Timeouts::DEFAULT.with_stream_idle(Duration::from_secs(2)));
    let started = tokio::time::Instant::now();
    let messages = [Message::User("probe".into())];
    let expired: Vec<_> = turns.stream(request(&messages)).collect().await;
    assert!(expired.iter().any(Result::is_err));
    assert_eq!(started.elapsed(), Duration::from_secs(2));
    let cancelled = tokio::time::timeout(
        Duration::from_secs(1),
        turns.stream(request(&messages)).collect::<Vec<_>>(),
    )
    .await;
    assert!(
        cancelled.is_err(),
        "caller cancellation must stop the silent stream"
    );
    let outcomes: Vec<_> = recorder.ended().iter().map(|turn| turn.cause).collect();
    assert_eq!(
        outcomes,
        [Some(FailureCause::Deadline), Some(FailureCause::Cancelled)]
    );
}

#[tokio::test]
async fn a_truncated_turn_reopens_without_an_observer() {
    let (mut connected, physical, _) = turns_with_stream(200, Generation::Truncated);
    connected.observer = None;
    let connected = connected.with_retry(Retry::DEFAULT.with_openings(2));
    let messages = [Message::User("probe".into())];
    let mut asked = request(&messages);
    asked.single_attempt = false;
    let chunks: Vec<_> = connected.stream(asked).collect().await;

    assert!(matches!(chunks.as_slice(), [Err(_)]));
    assert_eq!(
        *physical.paths.lock().unwrap(),
        ["/v1/responses", "/v1/responses"]
    );
}

/// Serves the supplied chunks as one streamed provider response.
struct Events(Vec<String>);

impl Send for Events {
    fn send(&self, _: http::Request<Bytes>) -> Sent {
        let chunks = self
            .0
            .clone()
            .into_iter()
            .map(|chunk| Ok(Bytes::from(format!("data: {chunk}\n\n"))));
        Box::pin(async move {
            Ok(http::Response::builder()
                .header(http::header::CONTENT_TYPE, "text/event-stream")
                .body(stream::iter(chunks).boxed())
                .unwrap())
        })
    }
}

#[tokio::test]
async fn a_truncated_attempt_reports_spend_before_the_error() {
    let usage = json!({"id":"turn","choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}});
    let route = Route::new(Api::Chat, "https://model.example/v1", None, 256, 8192).unwrap();
    let text = json!({"id":"turn","choices":[{"index":0,"delta":{"content":"partial answer"}}]});
    let model = Connected::new(
        route,
        MODEL,
        KEY,
        Events(vec![text.to_string(), usage.to_string()]),
    );
    let messages = [Message::User("hello".into())];
    let chunks: Vec<_> = model.stream(request(&messages)).collect().await;

    assert!(
        matches!(chunks.as_slice(), [Ok(Chunk::Text { text, .. }), Ok(Chunk::Usage(usage)), Err(_)] if text == "partial answer" && usage.input == 3 && usage.output == 2),
        "{chunks:?}"
    );
}

#[tokio::test]
async fn streaming_keeps_reasoning_and_both_valid_and_malformed_tool_arguments() {
    let route = Route::new(Api::Chat, "https://model.example/v1", None, 256, 8192).unwrap();
    let request_parts = [
        json!({"id":"turn","choices":[{"index":0,"delta":{"reasoning_content":"checking"}}]}),
        json!({"id":"turn","choices":[{"index":0,"delta":{"tool_calls":[
            {"index":0,"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"x\":1}"}},
            {"index":1,"id":"call_2","type":"function","function":{"name":"lookup","arguments":"{invalid"}}
        ]},"finish_reason":"tool_calls"}]}),
    ];
    let mut frames: Vec<_> = request_parts
        .iter()
        .map(serde_json::Value::to_string)
        .collect();
    frames.push("[DONE]".into());
    let model = Connected::new(route, MODEL, KEY, Events(frames));
    let messages = [Message::User("look up the result".into())];
    let chunks: Vec<_> = model.stream(request(&messages)).collect().await;

    assert!(chunks.iter().any(|chunk| matches!(chunk, Ok(Chunk::Text { kind: crate::TextKind::Reasoning, text }) if text == "checking")), "{chunks:?}");
    let calls: Vec<_> = chunks
        .iter()
        .filter_map(|chunk| match chunk {
            Ok(Chunk::Call(call)) => Some((call.id.as_str(), call.arguments.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        calls,
        [("call_1", json!({"x":1})), ("call_2", json!("{invalid"))],
        "{chunks:?}"
    );
}

#[tokio::test]
async fn an_unrecognized_provider_event_does_not_break_the_answer() {
    let unknown = json!({"type":"response.future_event","sequence_number":1});
    let done = json!({"type":"response.completed","response":{
        "id":"r","status":"completed","output":[{"type":"message","role":"assistant",
        "id":"m","content":[{"type":"output_text","text":"hello","annotations":[]}]}],
        "usage":{"input_tokens":3,"output_tokens":1,"total_tokens":4}
    }});
    let frames = [unknown, done]
        .iter()
        .map(serde_json::Value::to_string)
        .collect();
    let route = Route::new(Api::Responses, "https://model.example/v1", None, 256, 8192).unwrap();
    let model = Connected::new(route, MODEL, KEY, Events(frames));
    let messages = [Message::User("hello".into())];

    let chunks: Vec<_> = model.stream(request(&messages)).collect().await;

    assert_eq!(answered(&chunks), "hello", "{chunks:?}");
    assert!(
        matches!(chunks.last(), Some(Ok(Chunk::End(_)))),
        "{chunks:?}"
    );
}
