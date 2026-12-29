//! What a turn does with a provider that is busy, slow or out of quota: when
//! it sends or opens again, how long it waits, and when it gives up.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// A chat completion that answers `Hi`.
const ANSWER: &str = concat!(
    "data: {\"id\":\"r\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"}}]}\n\n",
    "data: {\"id\":\"r\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);
/// An overload a provider sends as the first event of a reply it began.
const OVERLOADED: &str = "data: {\"error\":{\"code\":\"server_error\",\"message\":\"busy\"}}\n\n";
/// A line a provider sends to show it is still there.
const KEEP_ALIVE: &str = ": keep-alive\n\n";

/// A provider answering each send with the next of its replies.
struct Replies(Mutex<VecDeque<http::Response<Body>>>);

impl Sender for Replies {
    fn send(&self, _: http::Request<Bytes>) -> Sent {
        let reply = self.0.lock().unwrap().pop_front().unwrap();
        Box::pin(async move { Ok(reply) })
    }
}

/// A reply of `status` whose body is `text`, at once.
fn reply(status: u16, text: &'static str) -> http::Response<Body> {
    let body = stream::iter([Ok(Bytes::from_static(text.as_bytes()))]);
    http::Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "text/event-stream")
        .body(body.boxed())
        .unwrap()
}

/// A chat model whose provider answers with `replies` in turn, and the replies
/// still unsent.
fn answering(replies: Vec<http::Response<Body>>) -> (Connected, Arc<Replies>) {
    let provider = Arc::new(Replies(Mutex::new(replies.into())));
    let route = Route::new(Api::Chat, "https://busy.example/v1", None, 37, 128_000).unwrap();
    let model = Connected::new(route, MODEL, KEY, Arc::clone(&provider));
    (model, provider)
}

/// What a turn that may be repeated answers on `model`, and how long it took.
async fn timed(model: &Connected) -> (Vec<crate::Result<Chunk>>, Duration) {
    let started = tokio::time::Instant::now();
    let messages = [Message::user("hello")];
    let asked = Request {
        reasoning_effort: None,
        single_attempt: false,
        ..request(&messages)
    };
    let chunks = model.stream(asked).collect().await;
    (chunks, started.elapsed())
}

// Value: an overload told inside a reply passes as one told by a status does,
// and the provider is given the same time to recover.
#[tokio::test(start_paused = true)]
async fn an_overload_inside_a_reply_is_opened_again_after_a_wait() {
    let (model, left) = answering(vec![
        reply(200, OVERLOADED),
        reply(200, OVERLOADED),
        reply(200, ANSWER),
    ]);

    let (chunks, took) = timed(&model).await;

    assert_eq!(answered(&chunks), "Hi", "{chunks:?}");
    assert!(left.0.lock().unwrap().is_empty());
    let least = Duration::from_secs(1 + 2);
    assert!(took >= least && took <= 2 * least, "{took:?}");
}

// Value: a refusal was already sent as often as it may be, so the turn is not
// opened again on top of that.
#[tokio::test(start_paused = true)]
async fn a_refusal_out_of_sends_is_not_opened_again() {
    let (model, left) = answering((0..6).map(|_| reply(503, "")).collect());

    let (chunks, _took) = timed(&model).await;

    assert_eq!(failure(chunks).status(), Some(503));
    assert_eq!(left.0.lock().unwrap().len(), 1, "five sends of the six");
}

// Value: a provider that shows it is still there is not silent, however long
// its model thinks.
#[tokio::test(start_paused = true)]
async fn a_provider_that_keeps_the_line_alive_is_not_cut_as_silent() {
    let lines = [KEEP_ALIVE, KEEP_ALIVE, KEEP_ALIVE, ANSWER];
    let slow = stream::iter(lines).then(async |line| {
        tokio::time::sleep(Duration::from_secs(200)).await;
        Ok(Bytes::from_static(line.as_bytes()))
    });
    let (model, _left) = answering(vec![reply(200, "").map(|_| slow.boxed())]);

    let (chunks, took) = timed(&model).await;

    assert_eq!(answered(&chunks), "Hi", "{chunks:?}");
    assert_eq!(took, Duration::from_secs(800));
}

// Value: the wait a provider asks for is not its silence, so an idle deadline
// shorter than that wait does not end the turn during it.
#[tokio::test(start_paused = true)]
async fn a_wait_between_sends_takes_nothing_from_the_idle_deadline() {
    let mut limited = reply(429, "");
    let asked = http::HeaderValue::from_static("45");
    limited
        .headers_mut()
        .insert(http::header::RETRY_AFTER, asked);
    let (model, _left) = answering(vec![limited, reply(200, ANSWER)]);
    let idle = crate::wire::Timeouts::DEFAULT.with_stream_idle(Duration::from_secs(30));

    let (chunks, took) = timed(&model.with_timeouts(idle)).await;

    assert_eq!(answered(&chunks), "Hi", "{chunks:?}");
    assert_eq!(took, Duration::from_secs(45));
}

// Value: Gemini names its wait in the refusal's body and in no header.
#[tokio::test(start_paused = true)]
async fn a_wait_named_only_in_the_refusals_body_is_honoured() {
    let limited =
        r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","details":[{"retryDelay":"34s"}]}}"#;
    let (model, _left) = answering(vec![reply(429, limited), reply(200, ANSWER)]);

    let (chunks, took) = timed(&model).await;

    assert_eq!(answered(&chunks), "Hi", "{chunks:?}");
    assert_eq!(took, Duration::from_secs(34));
}

// Value: a spent quota answers 429 as a busy provider does, and no wait
// refills it. What the refusal said still reaches the caller.
#[tokio::test(start_paused = true)]
async fn a_spent_quota_is_not_sent_again_and_keeps_its_name() {
    let spent = r#"{"error":{"code":"insufficient_quota","message":"no credit"}}"#;
    let (model, left) = answering(vec![reply(429, spent), reply(200, ANSWER)]);

    let (chunks, _took) = timed(&model).await;

    let refused = failure(chunks);
    assert_eq!(refused.status(), Some(429));
    assert_eq!(
        refused.provider_code().as_deref(),
        Some("insufficient_quota")
    );
    assert_eq!(left.0.lock().unwrap().len(), 1, "not sent again");
}

// Value: a provider can tell how long to wait inside a reply as well.
#[tokio::test(start_paused = true)]
async fn a_wait_named_inside_a_reply_is_honoured_up_to_the_ceiling() {
    for (named, took) in [("11s", Some(11)), ("2m0s", None)] {
        let limited = format!(
            "data: {{\"error\":{{\"code\":\"rate_limit_exceeded\",\"message\":\"Please try again in {named}.\"}}}}\n\n"
        );
        let body = stream::iter([Ok(Bytes::from(limited))]).boxed();
        let (model, left) = answering(vec![reply(200, "").map(|_| body), reply(200, ANSWER)]);

        let (chunks, waited) = timed(&model).await;

        assert_eq!(left.0.lock().unwrap().is_empty(), took.is_some(), "{named}");
        assert_eq!(waited, Duration::from_secs(took.unwrap_or(0)), "{chunks:?}");
    }
}

// Value: a refusal whose body never ends is read no further than the bound, the
// embedder's or the wire library's own, so it still ends the turn with its
// status and holds no more than that.
#[tokio::test(start_paused = true)]
async fn a_refusal_that_never_ends_is_read_no_further_than_its_bound() {
    const CHUNK: usize = 8 * 1024;
    const LIBRARY: usize = 1024 * 1024;
    const SENDS: usize = Retry::DEFAULT.attempts;
    for (bound, most) in [(None, LIBRARY), (Some(64 * 1024), 64 * 1024)] {
        let given = Arc::new(AtomicUsize::new(0));
        let endless = |_| {
            let given = Arc::clone(&given);
            let flood = stream::repeat_with(move || {
                given.fetch_add(CHUNK, Ordering::Relaxed);
                Ok(Bytes::from_static(&[b' '; CHUNK]))
            });
            reply(503, "").map(|_| flood.boxed())
        };
        let (mut model, _left) = answering((0..SENDS).map(endless).collect());
        model.reply_bound = bound;

        let (chunks, _took) = timed(&model).await;

        assert_eq!(failure(chunks).status(), Some(503), "{bound:?}");
        // Each send's refusal is read once for its wait, and the last one's
        // rest once more by the library.
        let read = given.load(Ordering::Relaxed);
        assert!(read <= (SENDS + 1) * (most + CHUNK), "{bound:?}: {read}");
    }
}

// Value: a refusal's body can trail its head, so it is given a second even when
// the backoff is set shorter, and the wait it names is not missed.
#[tokio::test(start_paused = true)]
async fn a_refusal_that_trails_its_head_is_still_read_under_a_short_backoff() {
    let late = stream::once(async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok(Bytes::from_static(
            br#"{"error":{"details":[{"retryDelay":"34s"}]}}"#,
        ))
    });
    let (model, _left) = answering(vec![
        reply(429, "").map(|_| late.boxed()),
        reply(200, ANSWER),
    ]);
    let short = Retry::DEFAULT.with_backoff(Duration::from_millis(1));

    let (chunks, took) = timed(&model.with_retry(short)).await;

    assert_eq!(answered(&chunks), "Hi", "{chunks:?}");
    assert_eq!(took, Duration::from_millis(34_500));
}

// Value: a refusal whose body stalls holds up the next send for a second and not
// for the idle deadline, since its status alone says enough. One built by hand is read once it ended
// and never again, as a stream that panics on that allows.
#[tokio::test(start_paused = true)]
async fn a_refusal_that_stalls_is_sent_again_and_an_ended_one_is_read_once() {
    let once = stream::unfold(Some(Bytes::new()), async |left| Some((Ok(left?), None)));
    let (model, _left) = answering(vec![
        reply(503, "").map(|_| stream::pending().boxed()),
        reply(503, "").map(|_| once.boxed()),
        reply(200, ANSWER),
    ]);

    let (chunks, took) = timed(&model).await;

    assert_eq!(answered(&chunks), "Hi", "{chunks:?}");
    let longest = Duration::from_secs(1 + 2 + 4);
    assert!(took <= longest, "{took:?}");
}
