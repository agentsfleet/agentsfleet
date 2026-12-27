//! The real HTTP client keeps bearer scope, status classes and base paths.
use std::time::Duration;

use super::{Method, RunnerApi, Verb, api, call, daemon};
use crate::config::Tuning;

#[tokio::test]
async fn the_http_client_sends_the_token_and_the_right_method() {
    let (base, mut seen) = daemon().await;
    let api = api(&base, "agt_r_token").unwrap();

    let posted = api
        .send(call(Verb::Mint, "/v1/credentials", Some(b"{\"a\":1}")))
        .await
        .unwrap();
    let read = api
        .send(call(Verb::Load, "/v1/memory", None))
        .await
        .unwrap();
    api.send(call(Verb::Mint, "/v1/credentials", None))
        .await
        .unwrap();

    let first = seen.recv().await.unwrap();
    let second = seen.recv().await.unwrap();
    let third = seen.recv().await.unwrap();
    assert_eq!(&*posted.bytes, b"{\"a\":1}");
    assert!(read.bytes.is_empty());
    assert!(!posted.created && !read.created, "a 200 created nothing");
    assert_eq!(
        (first.method, first.path.as_str()),
        (Method::POST, "/v1/credentials")
    );
    assert_eq!(first.authorization.as_deref(), Some("Bearer agt_r_token"));
    assert_eq!(first.content_type.as_deref(), Some("application/json"));
    assert_eq!(&*first.body, b"{\"a\":1}");
    assert_eq!(second.method, Method::GET);
    assert_eq!(second.content_type, None);
    assert_eq!(third.method, Method::POST);
}

/// A 201 reads as created, which an access request ends its run waiting on;
/// any other 2xx does not.
#[tokio::test]
async fn the_http_client_says_when_a_reply_created_what_it_answers_for() {
    let (base, _seen) = daemon().await;
    let api = api(&base, "agt_r_token").unwrap();

    let created = api
        .send(call(Verb::Access, "/status/201", Some(b"{\"g\":1}")))
        .await
        .unwrap();
    let accepted = api
        .send(call(Verb::Access, "/status/202", Some(b"{}")))
        .await
        .unwrap();

    assert!(created.created);
    assert_eq!(&*created.bytes, b"{\"g\":1}");
    assert!(!accepted.created);
}

#[tokio::test]
async fn the_http_client_classifies_every_status_class() {
    let (base, _seen) = daemon().await;
    let api = api(&base, "agt_r_token").unwrap();

    let busy = api
        .send(call(Verb::DurableTaskCheckpointPlan, "/status/503", None))
        .await
        .unwrap_err();
    let gateway = api
        .send(call(Verb::DurableTaskCheckpointPlan, "/status/502", None))
        .await
        .unwrap_err();
    let throttled = api
        .send(call(Verb::Mint, "/status/429-after-3", None))
        .await
        .unwrap_err();
    let timeout = api
        .send(call(Verb::Me, "/status/408", None))
        .await
        .unwrap_err();
    let lost = api
        .send(call(Verb::Mint, "/status/409", Some(b"{}")))
        .await
        .unwrap_err();
    let unauthorized = api
        .send(call(Verb::Mint, "/status/401", Some(b"{}")))
        .await
        .unwrap_err();

    assert_eq!(
        busy.code(),
        af_core::error_code::DURABLE_TASK_STORAGE_UNAVAILABLE
    );
    assert_eq!(
        gateway.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    assert!(
        busy.is_retryable()
            && gateway.is_retryable()
            && throttled.is_retryable()
            && timeout.is_retryable()
    );
    assert_eq!(throttled.retry_after(), Some(Duration::from_secs(3)));
    assert_eq!(lost.refusal_code(), Some(af_core::error_code::RUN_LOST));
    assert!(!lost.is_retryable());
    assert!(unauthorized.is_unauthorized());
}

#[tokio::test]
async fn an_unreachable_daemon_is_a_transport_failure() {
    let api = api("http://127.0.0.1:1", "agt_r_token").unwrap();

    let failure = api.send(call(Verb::Mint, "/x", None)).await.unwrap_err();

    assert!(failure.is_retryable());
}

#[test]
fn a_token_no_header_can_carry_is_refused_before_any_call() {
    let refused = api("http://127.0.0.1:1", "agt_r\nbad").unwrap_err();

    assert!(
        refused.to_string().contains("a header cannot carry"),
        "{refused}"
    );
}

#[tokio::test]
async fn a_route_joins_under_the_daemons_path_prefix() {
    let (base, mut seen) = daemon().await;
    let api = api(&format!("{base}gateway"), "agt_r_token").unwrap();

    api.send(call(Verb::Mint, "/v1/runners/me/credentials/mint", None))
        .await
        .unwrap();

    assert_eq!(
        seen.recv().await.unwrap().path,
        "/gateway/v1/runners/me/credentials/mint"
    );
}

// Value: protects=a publication of many files is waited for while the daemon
// writes it; fails_when=the runner gives up after an ordinary call's time and
// reports a publication nobody can confirm; seam=a daemon that never answers,
// one ordinary call beside a publication.
#[tokio::test]
async fn a_publication_is_given_longer_than_any_other_call() {
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", silent.local_addr().unwrap());
    let api = api(&base, "agt_r_token").unwrap();
    let waits = async |verb| {
        let started = tokio::time::Instant::now();
        let failure = api.send(call(verb, "/x", Some(b"{}"))).await.unwrap_err();
        assert!(failure.is_retryable());
        started.elapsed()
    };
    tokio::time::pause();

    let ordinary = waits(Verb::Mint).await;
    let publication = waits(Verb::DurableTaskEffectPublish).await;

    let timeout = Tuning::DEFAULT.call_timeout;
    let publishing = timeout + Duration::from_secs(180);
    assert!((timeout..timeout + Duration::from_secs(1)).contains(&ordinary));
    assert!((publishing..publishing + Duration::from_secs(1)).contains(&publication));
}
