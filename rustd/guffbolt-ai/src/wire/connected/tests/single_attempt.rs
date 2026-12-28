//! A request that must not be repeated is sent once, whatever the provider
//! answers; any other is still sent again under the retry.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// The statuses a provider answers a request it may have begun to serve.
const FAULTS: [u16; 3] = [500, 502, 504];

/// A provider answering every send with `status`, its sends counted.
struct Faulty {
    status: http::StatusCode,
    sends: AtomicUsize,
}

impl Sender for Faulty {
    fn send(&self, _: http::Request<Bytes>) -> Sent {
        self.sends.fetch_add(1, Ordering::SeqCst);
        let response = http::Response::builder()
            .status(self.status)
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(stream::empty().boxed())
            .unwrap();
        Box::pin(async move { Ok(response) })
    }
}

/// The sends a provider answering `status` saw of one turn, and the retries
/// its observer heard of, after the turn failed with that status.
async fn sends(status: u16, single_attempt: bool) -> (usize, usize) {
    let provider = Arc::new(Faulty {
        status: http::StatusCode::from_u16(status).unwrap(),
        sends: AtomicUsize::new(0),
    });
    let route = Route::new(Api::Chat, "https://faulty.example/v1", None, 37, 128_000).unwrap();
    let recorder = Recorder::new();
    let model =
        Connected::new(route, MODEL, KEY, Arc::clone(&provider))
            .with_observer(Arc::<Recorder>::clone(&recorder));
    let messages = [Message::user("hello")];
    let asked = Request {
        reasoning_effort: None,
        single_attempt,
        ..request(&messages)
    };

    let chunks: Vec<_> = model.stream(asked).collect().await;

    let failed = failure(chunks);
    assert_eq!(failed.status(), Some(status), "{failed:?}");
    let retries = recorder
        .seen()
        .into_iter()
        .filter(|seen| matches!(seen, Seen::Retrying(_)))
        .count();
    (provider.sends.load(Ordering::SeqCst), retries)
}

// Value: a provider that answered a fault may have begun the work, so a
// request that must not be repeated reaches it once.
#[tokio::test(start_paused = true)]
async fn a_single_attempt_request_is_sent_once_to_a_provider_answering_a_server_fault() {
    for status in FAULTS {
        assert_eq!(sends(status, true).await, (1, 0), "status {status}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_that_may_be_repeated_is_sent_again_after_a_server_fault() {
    for status in FAULTS {
        assert_eq!(
            sends(status, false).await,
            (Retry::DEFAULT.attempts, Retry::DEFAULT.attempts - 1),
            "status {status}"
        );
    }
}
