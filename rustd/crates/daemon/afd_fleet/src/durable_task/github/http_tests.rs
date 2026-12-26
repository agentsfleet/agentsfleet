//! One bounded request per call: only `200` and `201` answer, GitHub's rate
//! limits become a cooldown, and a body past one runner message is refused.

use std::time::Duration;

use af_core::clock;
use serde_json::{Value, json};

use super::super::double::{Origin, Reply};
use crate::{Result, durable_task::DurableTaskRefusal, error::ErrorKind};

/// What a remote failure told the caller.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Status(u16),
    Cooldown(u16, jiff::Timestamp),
}

fn answer<T>(result: Result<T>) -> Option<Answer> {
    match result.err()?.kind() {
        ErrorKind::DurableTaskRemoteStatus { status } => Some(Answer::Status(*status)),
        ErrorKind::DurableTaskRemoteCooldown { status, until } => {
            Some(Answer::Cooldown(*status, *until))
        }
        _ => None,
    }
}

/// The instant a cooldown with `expected` as its status lasts until.
fn cooldown<T>(result: Result<T>, expected: u16) -> Option<jiff::Timestamp> {
    match answer(result)? {
        Answer::Cooldown(status, until) if status == expected => Some(until),
        Answer::Cooldown(..) | Answer::Status(_) => None,
    }
}

fn refusal<T>(result: Result<T>) -> Option<DurableTaskRefusal> {
    match result.err()?.kind() {
        ErrorKind::DurableTaskRefused { reason } => Some(*reason),
        _ => None,
    }
}

const REPOSITORY: &str = "/repos/example/linkwarden";

#[tokio::test]
async fn only_a_read_session_lends_its_credential() {
    let origin = Origin::start(Vec::new()).await;
    let reader = origin.session(true);
    let publisher = origin.session(false);

    assert_eq!(
        reader
            .read_credential()
            .map(|credential| credential.token.as_str().to_owned())
            .ok(),
        Some("native-test-read-token".to_owned())
    );
    assert_eq!(
        refusal(publisher.read_credential()),
        Some(DurableTaskRefusal::InvalidTarget)
    );
}

#[tokio::test]
async fn a_session_past_its_deadline_sends_nothing() {
    let origin = Origin::start(Vec::new()).await;
    let session = origin
        .session(true)
        .with_deadline(jiff::Timestamp::UNIX_EPOCH);

    assert_eq!(
        refusal(session.get::<Value>(REPOSITORY).await),
        Some(DurableTaskRefusal::StaleState)
    );
    assert_eq!(origin.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_json_answer_is_read_from_the_fixed_origin_with_its_query() {
    let origin = Origin::start(vec![Reply::json(&json!({"total_count": 0}))]).await;
    let target = "/repos/example/linkwarden/actions/runs?head_sha=abc&per_page=100";

    let read = origin.session(true).get::<Value>(target).await.ok();

    assert_eq!(read, Some(json!({"total_count": 0})));
    assert_eq!(origin.requests(), [format!("GET {target}")]);
}

#[tokio::test]
async fn a_status_other_than_ok_or_created_is_a_remote_status() {
    for (reply, status) in [
        (Reply::status(404), 404),
        (Reply::status(500), 500),
        (
            Reply::status(403).header("x-ratelimit-remaining", "5".to_owned()),
            403,
        ),
    ] {
        let origin = Origin::start(vec![reply]).await;
        let result = origin.session(true).get::<Value>(REPOSITORY).await;
        let code = result.as_ref().err().map(|error| error.code().as_str());

        assert_eq!(code, Some("UZ-DT-010"), "{status}");
        assert_eq!(answer(result), Some(Answer::Status(status)));
        assert_eq!(origin.requests(), [format!("GET {REPOSITORY}")]);
    }
}

/// An exhausted primary limit answers `403` and names the second it resets.
// Value: protects=a renamed or transferred repository is still read and written,
// and the credential never leaves GitHub's host; fails_when=a redirect is an
// error, is followed to another host, or is followed without end; seam=one
// session over the fixed origin.
#[tokio::test]
async fn a_moved_repository_is_followed_once_and_only_on_the_same_host() {
    let moved = |status, to: &str| Reply::status(status).header("location", to.to_owned());
    let new = "https://api.github.com/repositories/42/pulls/9";
    let origin = Origin::start(vec![
        moved(301, new),
        Reply::json(&json!({"id": 1})),
        moved(307, "/repositories/42/git/trees"),
        Reply::json(&json!({"id": 2})),
        moved(301, "https://example.test/repositories/42"),
        moved(301, new),
        moved(301, new),
    ])
    .await;
    let session = origin.session(false);

    let read: Value = session.get(REPOSITORY).await.unwrap_or_default();
    assert_eq!(read, json!({"id": 1}));
    let body = json!({"tree": []});
    let written: Value = session.post(REPOSITORY, &body).await.unwrap_or_default();
    assert_eq!(written, json!({"id": 2}));
    assert_eq!(origin.last_body(), body, "the body goes to the new address");
    for why in ["another host", "a second redirect"] {
        assert_eq!(
            answer(session.get::<Value>(REPOSITORY).await),
            Some(Answer::Status(301)),
            "{why}"
        );
    }
    assert_eq!(
        origin.requests(),
        [
            format!("GET {REPOSITORY}"),
            "GET /repositories/42/pulls/9".to_owned(),
            format!("POST {REPOSITORY}"),
            "POST /repositories/42/git/trees".to_owned(),
            format!("GET {REPOSITORY}"),
            format!("GET {REPOSITORY}"),
            "GET /repositories/42/pulls/9".to_owned(),
        ]
    );
}

#[tokio::test]
async fn an_exhausted_rate_limit_cools_down_until_its_reset() {
    let reset = clock::now().as_second() + 600;
    let origin = Origin::start(vec![
        Reply::status(403)
            .header("x-ratelimit-remaining", "0".to_owned())
            .header("x-ratelimit-reset", reset.to_string()),
    ])
    .await;

    let result = origin.session(true).get::<Value>(REPOSITORY).await;

    assert_eq!(
        answer(result),
        jiff::Timestamp::from_second(reset)
            .ok()
            .map(|until| Answer::Cooldown(403, until))
    );
}

#[tokio::test]
async fn a_secondary_limit_cools_down_for_its_retry_after() {
    let origin = Origin::start(vec![
        Reply::status(429).header("retry-after", "120".to_owned()),
    ])
    .await;

    let before = clock::now();
    let result = origin.session(true).get::<Value>(REPOSITORY).await;
    let after = clock::now();

    let until = cooldown(result, 429);
    let (earliest, latest) = (
        clock::after(before, Duration::from_secs(120)),
        clock::after(after, Duration::from_secs(120)),
    );
    assert!(
        until.is_some_and(|until| earliest <= until && until <= latest),
        "{until:?}"
    );
}

/// A reset already past says nothing about when to retry, so the cooldown is
/// the five-minute default.
#[tokio::test]
async fn a_limit_without_a_future_instant_cools_down_for_five_minutes() {
    let origin = Origin::start(vec![
        Reply::status(429).header("x-ratelimit-reset", "1".to_owned()),
    ])
    .await;

    let before = clock::now();
    let result = origin.session(true).get::<Value>(REPOSITORY).await;
    let after = clock::now();

    let until = cooldown(result, 429);
    let (earliest, latest) = (
        clock::after(before, Duration::from_secs(300)),
        clock::after(after, Duration::from_secs(300)),
    );
    assert!(
        until.is_some_and(|until| earliest <= until && until <= latest),
        "{until:?}"
    );
}

// Value: protects=a pull request whose folder or check listing is long is read;
// fails_when=a reply of a few MiB is refused as a wrong target; seam=the bytes
// one reply may hold, at the bound and past it.
#[tokio::test]
async fn a_body_is_read_up_to_one_runner_message() {
    let most = af_wire::protocol::MESSAGE_BYTES_MAX;
    let mut largest = vec![b' '; most - 1];
    largest.push(b'1');
    let origin = Origin::start(vec![Reply::raw(largest), Reply::raw(vec![b' '; most + 1])]).await;
    let session = origin.session(true);

    assert_eq!(session.get::<Value>(REPOSITORY).await.ok(), Some(json!(1)));
    assert_eq!(
        refusal(session.get::<Value>(REPOSITORY).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
}
