//! A connected model estimates the immutable request locally before opening
//! its real stream, opens a turn again only while nothing was shown or spent, and
//! holds the bounds an embedder set, and no others.

#![expect(clippy::unwrap_used, reason = "fixture preconditions must fail loudly")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{StreamExt as _, stream};

use super::Connected;
use crate::wire::observe::FailureCause;
use crate::wire::recorder::{Recorder, Seen, Unwritten};
use crate::wire::transport::{Body, SendError, Sender, Sent};
use crate::wire::{Api, Retry, Route};
use crate::{Chunk, Inputs, Kind, Media, MediaType, Message, Model as _, Part, Request};

#[cfg(feature = "reqwest")]
mod bounds;
mod events;
mod model_id;

const CONTEXT_TOKENS: u32 = 1024;
/// Repetitions of a source line that fit the window with room to answer.
const SOURCE_REPEATS: usize = 16;
/// Repetitions of a source line whose estimate fills the window.
const PAST_THE_WINDOW: usize = 512;
const KEY: &str = "private-runtime-key";
const MODEL: &str = "model-next";
const PROVIDER: &str = "openai";
const TYPE: &str = "type";
const ID: &str = "id";
const INPUT: &str = "input_tokens";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Generation {
    Complete,
    Silent,
    Truncated,
}

/// A Responses provider, recording each path sent.
struct Physical {
    paths: Mutex<Vec<String>>,
    models: Mutex<Vec<String>>,
    bodies: Mutex<Vec<String>>,
    generation: Generation,
}

impl Sender for Physical {
    fn send(&self, request: http::Request<Bytes>) -> Sent {
        self.paths
            .lock()
            .unwrap()
            .push(request.uri().path().to_owned());
        self.bodies
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(request.body()).into_owned());
        let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap();
        self.models.lock().unwrap().push(
            body.get("model")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        );
        let silent = self.generation == Generation::Silent;
        let truncated = self.generation == Generation::Truncated;
        Box::pin(async move {
            let body = if truncated {
                String::new()
            } else {
                let response = serde_json::json!({TYPE:"response.completed","response":{
                    ID:"r","status":"completed","output":[{TYPE:"message","role":"assistant",
                    ID:"m","content":[{TYPE:"output_text","text":"answer","annotations":[]}]}],
                    "usage":{INPUT:123,"output_tokens":2,"total_tokens":125}}});
                format!("event: response.completed\ndata: {response}\n\n")
            };
            let streamed: Body = if silent {
                stream::pending().boxed()
            } else {
                stream::once(async move { Ok(Bytes::from(body)) }).boxed()
            };
            let mut response = http::Response::new(streamed);
            response.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("text/event-stream"),
            );
            Ok(response)
        })
    }
}

fn turns() -> (Connected, Arc<Physical>, Arc<Recorder>) {
    turns_with_stream(Generation::Complete)
}

fn turns_with_stream(generation: Generation) -> (Connected, Arc<Physical>, Arc<Recorder>) {
    let route = Route::new(
        Api::Responses,
        "https://api.openai.com/v1",
        Some(PROVIDER),
        37,
        CONTEXT_TOKENS,
    )
    .unwrap();
    let physical = Arc::new(Physical {
        paths: Mutex::default(),
        models: Mutex::default(),
        bodies: Mutex::default(),
        generation,
    });
    let recorder = Recorder::new();
    let connected =
        Connected::new(route, MODEL, KEY, Arc::clone(&physical))
            .with_observer(Arc::<Recorder>::clone(&recorder));
    (connected, physical, recorder)
}

fn request(messages: &[Message]) -> Request<'_> {
    Request {
        model: MODEL,
        instructions: "private pinned state",
        messages,
        tools: &[],
        cache_key: "",
        max_output_tokens: Some(37),
        single_attempt: true,
    }
}

#[tokio::test]
async fn configured_opening_budget_stops_truncated_unpaid_generations() {
    for openings in [1, 2] {
        let (turns, physical, recorder) = turns_with_stream(Generation::Truncated);
        let turns = turns.with_retry(Retry::DEFAULT.with_openings(openings));
        let messages = [Message::user("probe")];
        let mut request = request(&messages);
        request.single_attempt = false;
        let chunks: Vec<_> = turns.stream(request).collect().await;
        assert!(chunks.iter().any(Result::is_err));
        let paths = physical.paths.lock().unwrap();
        assert_eq!(paths.len(), openings);
        assert!(paths.iter().all(|path| path == "/v1/responses"));
        let reopened = recorder
            .seen()
            .into_iter()
            .filter(|seen| matches!(seen, Seen::Reopened(..)))
            .count();
        assert_eq!(reopened, openings - 1);
    }
}

#[tokio::test]
async fn each_turn_is_estimated_locally_and_calibrated_against_reported_usage() {
    let (turns, physical, recorder) = turns();
    for text in ["private first source ", "private second source "] {
        let messages = [Message::user(text.repeat(SOURCE_REPEATS))];
        let chunks: Vec<_> = turns.stream(request(&messages)).collect().await;
        assert!(chunks.iter().all(Result::is_ok));
        assert!(
            chunks
                .iter()
                .any(|chunk| matches!(chunk, Ok(Chunk::Usage(_))))
        );
    }
    assert_eq!(
        *physical.paths.lock().unwrap(),
        ["/v1/responses", "/v1/responses"]
    );
    let calibration = recorder.measured();
    assert_eq!(calibration.len(), 2);
    assert!(
        calibration
            .iter()
            .all(|measured| measured.measured_input_tokens > 0
                && measured.actual_input_tokens == 123)
    );
    let rendered = format!("{:?}{turns:?}", recorder.seen());
    assert!(!rendered.contains("private "));
    assert!(!rendered.contains(KEY));
}

// Value: an embedder that writes none of the observer's methods gets the
// same turn as one that records them: counted, answered, and reopened while
// nothing was shown.
#[tokio::test]
async fn an_observer_that_writes_nothing_leaves_each_turn_as_it_was() {
    let (counted, physical, _recorder) = turns();
    let counted = counted.with_observer(Arc::new(Unwritten));
    let messages = [Message::user("private source ".repeat(SOURCE_REPEATS))];
    let chunks: Vec<_> = counted.stream(request(&messages)).collect().await;
    assert!(chunks.iter().all(Result::is_ok));
    assert!(chunks.iter().any(|chunk| matches!(
        chunk,
        Ok(Chunk::Text { text, .. }) if text == "answer"
    )));
    assert_eq!(*physical.paths.lock().unwrap(), ["/v1/responses"]);

    let (cut, physical, _recorder) = turns_with_stream(Generation::Truncated);
    let cut = cut
        .with_observer(Arc::new(Unwritten))
        .with_retry(Retry::DEFAULT.with_openings(2));
    let messages = [Message::user("probe")];
    let mut asked = request(&messages);
    asked.single_attempt = false;
    let chunks: Vec<_> = cut.stream(asked).collect().await;
    assert!(chunks.iter().any(Result::is_err));
    assert_eq!(
        *physical.paths.lock().unwrap(),
        ["/v1/responses", "/v1/responses"]
    );
}

#[tokio::test]
async fn input_past_the_window_never_opens_a_paid_attempt() {
    let (turns, physical, _recorder) = turns();
    let messages = [Message::user("private source ".repeat(PAST_THE_WINDOW))];
    let chunks: Vec<_> = turns.stream(request(&messages)).collect().await;
    assert_eq!(chunks.len(), 1);
    assert!(
        chunks
            .first()
            .is_some_and(|chunk| chunk.as_ref().is_err_and(crate::Error::is_invalid_request))
    );
    assert!(
        physical.paths.lock().unwrap().is_empty(),
        "nothing was sent"
    );
}

#[test]
fn a_connected_model_prints_its_api_and_model_and_never_its_key() {
    let (turns, _physical, _recorder) = turns();

    let rendered = format!("{turns:?}");

    assert!(rendered.contains("Responses"), "{rendered}");
    assert!(rendered.contains(MODEL), "{rendered}");
    assert!(!rendered.contains(KEY), "{rendered}");
    assert!(turns.inputs().contains(Kind::Image));
    assert_eq!(turns.route().host(), "api.openai.com");
}

#[test]
fn a_measure_counts_the_routes_own_wire() {
    let (turns, physical, _recorder) = turns();
    let messages = [Message::user("hello")];

    let measured = turns.measure(request(&messages)).unwrap();

    assert!(measured > 0);
    assert!(
        physical.paths.lock().unwrap().is_empty(),
        "nothing was sent"
    );
}

/// The answer text a turn streamed; only the suites over the default transport
/// read it.
#[cfg(feature = "reqwest")]
fn answered(chunks: &[crate::Result<Chunk>]) -> String {
    chunks
        .iter()
        .filter_map(|chunk| match chunk {
            Ok(Chunk::Text {
                kind: crate::TextKind::Answer,
                text,
            }) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The one failure `chunks` ended on.
fn failure(chunks: Vec<crate::Result<Chunk>>) -> crate::Error {
    let mut failures: Vec<_> = chunks.into_iter().filter_map(Result::err).collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    failures.pop().unwrap()
}

/// A transport that refuses everything it is asked to send, as an
/// embedder's guard refuses a destination it never dials.
#[derive(Default)]
struct Guarded {
    sends: std::sync::atomic::AtomicUsize,
}

impl Sender for Guarded {
    fn send(&self, _: http::Request<Bytes>) -> Sent {
        self.sends.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async {
            Err(SendError::Refused(Box::new(std::io::Error::other(
                "the destination resolves to a private address",
            ))))
        })
    }
}

// Value: a destination the embedder's guard refused is refused the same way
// on every send, so neither the retry nor a reopening repeats it.
#[tokio::test]
async fn a_send_the_guard_refused_is_not_retried() {
    let guard = Arc::new(Guarded::default());
    let route = Route::new(Api::Chat, "https://private.example/v1", None, 37, 128_000).unwrap();
    let recorder = Recorder::new();
    let connected =
        Connected::new(route, MODEL, KEY, Arc::clone(&guard))
            .with_observer(Arc::<Recorder>::clone(&recorder));
    let messages = [Message::user("hello")];
    let mut asked = request(&messages);
    asked.single_attempt = false;

    let chunks: Vec<_> = connected.stream(asked).collect().await;

    let refused = failure(chunks);
    assert!(refused.is_refused(), "{refused:?}");
    assert_eq!(guard.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        !recorder
            .seen()
            .iter()
            .any(|seen| matches!(seen, Seen::Retrying(_) | Seen::Reopened(..))),
        "{:?}",
        recorder.seen()
    );
}

// Dimension 2.3 — a connection never claims a kind its wire cannot send, and
// substitutes the named not-sent line instead of rig's generic placeholder.
#[tokio::test]
async fn a_connection_never_claims_a_kind_it_cannot_send() {
    let cases = [
        (
            Api::Messages,
            None,
            Inputs::TEXT.with(Kind::Audio),
            Kind::Audio,
            Media::new(MediaType::Wav, Bytes::from_static(b"RIFF")).with_name("clip.wav"),
            "[audio \\\"clip.wav\\\" not sent: this request cannot carry audio]",
        ),
        (
            Api::Chat,
            Some("deepseek"),
            Inputs::TEXT_AND_IMAGE,
            Kind::Image,
            Media::new(MediaType::Png, Bytes::from_static(b"\x89PNG")).with_name("shot.png"),
            "[image \\\"shot.png\\\" not sent: this request cannot carry image]",
        ),
    ];
    for (api, dialect, configured, dropped, media, expected) in cases {
        let route = Route::new(api, "https://api.example/v1", dialect, 37, 8192).unwrap();
        let physical = Arc::new(Physical {
            paths: Mutex::default(),
            models: Mutex::default(),
            bodies: Mutex::default(),
            generation: Generation::Truncated,
        });
        let conn = Connected::new(route, MODEL, KEY, Arc::clone(&physical)).with_inputs(configured);
        assert!(!conn.inputs().contains(dropped), "{api:?} {dialect:?}");
        let msgs = [Message::user_parts(vec![
            Part::text("check"),
            Part::media(media),
        ])];
        let _: Vec<_> = conn.stream(request(&msgs)).collect().await;
        assert!(
            physical.bodies.lock().unwrap().join("").contains(expected),
            "{api:?} {dialect:?}"
        );
    }
}
