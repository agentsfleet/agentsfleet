//! Both production purposes use this reader; fixtures cross the real SDK HTTP boundary.
#![expect(clippy::unwrap_used, reason = "fixture preconditions must fail loudly")]

use super::*;
use crate::wire::route::Api;
use crate::wire::transport::{Body, HttpTransport, SendError, Sender, Sent};
use bytes::Bytes;
use futures_util::stream;
use rig_core::message::Message;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

mod observing;
mod timing;

use crate::wire::recorder::Recorder;

/// The observer a turn reports to `recorder` through.
fn observing(recorder: &Arc<Recorder>) -> Arc<dyn Observer> {
    Arc::<Recorder>::clone(recorder)
}

/// The one item `items` holds.
fn only<T: std::fmt::Debug>(items: Vec<T>) -> T {
    assert_eq!(items.len(), 1, "{items:?}");
    items.into_iter().next().unwrap()
}

const TEXT: &str = "data: {\"id\":\"r\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi 🌿\"},\"finish_reason\":null}]}\n\n";
const USAGE: &str = "data: {\"id\":\"r\",\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\n";
const STOP: &str = "data: {\"id\":\"r\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";

struct Physical {
    body: Mutex<Option<Body>>,
    sends: AtomicUsize,
}

impl std::fmt::Debug for Physical {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Physical").finish_non_exhaustive()
    }
}

impl Sender for Physical {
    fn send(&self, _: http::Request<Bytes>) -> Sent {
        self.sends.fetch_add(1, Ordering::Relaxed);
        let body = self.body.lock().unwrap().take().unwrap();
        Box::pin(async move {
            Ok(http::Response::builder()
                .header(http::header::CONTENT_TYPE, "text/event-stream")
                .body(body)
                .unwrap())
        })
    }
}

fn open(body: Body, observer: Option<Arc<dyn Observer>>) -> (StreamTurn, Arc<Physical>) {
    open_within(READ_TIMEOUT, body, observer)
}

/// [`open`], the provider allowed `idle` of silence.
fn open_within(
    idle: Duration,
    body: Body,
    observer: Option<Arc<dyn Observer>>,
) -> (StreamTurn, Arc<Physical>) {
    let physical = Arc::new(Physical {
        body: Mutex::new(Some(body)),
        sends: AtomicUsize::new(0),
    });
    let transport = HttpTransport::new(Arc::<Physical>::clone(&physical)).with_idle(idle);
    let route = Route::new(Api::Chat, "https://model.example/v1", None, 37, 128_000).unwrap();
    let model = route.model("configured-model", "private-credential", transport);
    let turn = StreamTurn::open(
        &route,
        &model,
        CompletionRequest::new(Message::user("private prompt")),
        observer,
    )
    .unwrap();
    (turn, physical)
}

fn channel() -> (mpsc::Sender<Result<Bytes, SendError>>, Body) {
    let (tx, rx) = mpsc::channel(8);
    let body = stream::unfold(rx, async |mut rx| rx.recv().await.map(|item| (item, rx)));
    (tx, Box::pin(body))
}

/// A reset mid-body, as the transport reports one.
fn reset(reason: &str) -> SendError {
    SendError::Failed(Box::new(std::io::Error::other(reason.to_owned())))
}

// Value: protects=first text arrives while the provider body is still open;
// fails_when=any shared HTTP or SDK layer collects the response before yielding.
#[tokio::test]
async fn first_text_arrives_before_the_provider_closes_its_response() {
    let (tx, body) = channel();
    let (mut turn, physical) = open(body, None);
    tx.send(Ok(Bytes::from_static(TEXT.as_bytes())))
        .await
        .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let StreamEvent::Text { text, .. } = turn.next().await.unwrap().unwrap() {
                break text;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(first, "Hi 🌿");
    assert!(!tx.is_closed(), "the provider has not finished sending");
    tx.send(Ok(Bytes::from_static(USAGE.as_bytes())))
        .await
        .unwrap();
    tx.send(Ok(Bytes::from_static(STOP.as_bytes())))
        .await
        .unwrap();
    drop(tx);
    let result = turn.finish().await;
    assert!(result.failure.is_none());
    assert_eq!(
        result.response.usage.input_tokens,
        Some(3),
        "{:?}",
        result.response.raw
    );
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

// Value: a request rig refuses to prepare, here one with no message, is the
// caller's error before any byte is sent.
#[test]
fn a_request_with_no_message_is_refused_before_anything_is_sent() {
    let physical = Arc::new(Physical {
        body: Mutex::new(None),
        sends: AtomicUsize::new(0),
    });
    let transport = HttpTransport::new(Arc::<Physical>::clone(&physical));
    let route = Route::new(Api::Chat, "https://model.example/v1", None, 37, 128_000).unwrap();
    let model = route.model("configured-model", "private-credential", transport);
    let mut empty = CompletionRequest::new(Message::user("private prompt"));
    empty.chat_history.clear();

    let refused = StreamTurn::open(&route, &model, empty, None).err().unwrap();

    assert!(refused.is_invalid_request(), "{refused:?}");
    assert_eq!(physical.sends.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn fragmented_unicode_and_framing_are_decoded_by_the_sdk() {
    let wire = format!("{TEXT}{USAGE}{STOP}");
    let chunks: Vec<_> = wire
        .bytes()
        .map(|byte| Bytes::from(vec![byte]))
        .map(Ok)
        .collect();
    let (mut turn, physical) = open(Box::pin(stream::iter(chunks)), None);
    let mut answer = String::new();
    while let Some(item) = turn.next().await {
        if let StreamEvent::Text { text, .. } = item.unwrap() {
            answer.push_str(&text);
        }
    }
    let result = turn.finish().await;
    assert_eq!(answer, "Hi 🌿");
    assert!(result.failure.is_none());
    assert_eq!(result.response.usage.output_tokens, Some(2));
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_cut_response_retains_usage_and_never_becomes_a_completed_reply() {
    let pieces = [
        Ok(Bytes::from_static(TEXT.as_bytes())),
        Ok(Bytes::from_static(USAGE.as_bytes())),
        Err(reset("fixture disconnect")),
    ];
    let (turn, physical) = open(Box::pin(stream::iter(pieces)), None);
    let result = turn.finish().await;
    assert_eq!(result.cause(), Some(FailureCause::Provider));
    assert_eq!(
        result.response.usage.input_tokens,
        Some(3),
        "{:?}",
        result.response.raw
    );
    assert_eq!(result.response.usage.output_tokens, Some(2));
    assert!(
        result.into_response().is_err(),
        "partial output cannot authorize execution"
    );
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn the_idle_deadline_ends_a_silent_provider_without_resending() {
    let (_tx, body) = channel();
    let (mut turn, physical) = open_within(Duration::from_secs(2), body, None);
    assert!(matches!(
        turn.next().await,
        Some(Err(FailureCause::Deadline))
    ));
    assert!(turn.next().await.is_none());
    let result = turn.finish().await;
    assert_eq!(result.cause(), Some(FailureCause::Deadline));
    assert_eq!(result.response.usage.input_tokens, None);
    assert!(
        result
            .failure
            .unwrap()
            .into_error()
            .to_string()
            .contains("deadline")
    );
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn the_shared_inactivity_bound_ends_an_unbounded_silent_turn() {
    let (_tx, body) = channel();
    let (mut turn, physical) = open(body, None);
    assert!(matches!(
        turn.next().await,
        Some(Err(FailureCause::Deadline))
    ));
    assert_eq!(physical.sends.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn diagnostics_never_include_private_text_or_credentials() {
    let (turn, _) = open(Box::pin(stream::empty()), None);
    assert!(!format!("{turn:?}").contains("private"));
    let result = turn.finish().await;
    assert!(!format!("{result:?}").contains("private"));
    assert!(
        result.failure.is_some(),
        "empty response cannot prove completion"
    );
}
