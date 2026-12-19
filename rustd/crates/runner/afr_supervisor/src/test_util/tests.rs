//! The healthy daemon's routes agree with the client's: a request the client
//! sends for a verb is answered, by path, as that verb is.

#![expect(
    clippy::unwrap_used,
    reason = "test module: a fake daemon that cannot answer is a broken test"
)]

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::memory::{MemoryPushRequest, MemoryRecallRequest};
use af_wire::runner::{AssignedPolicy, HeartbeatRequest, NetworkPolicy, SandboxTier};
use af_wire::usage::RequestLines;
use bytes::Bytes;

use super::{Healthy, RUN_ID};
use crate::test_support::{drain, json, plane};

/// A daemon assigning a deny-all posture, beating every half second.
fn healthy() -> Healthy {
    Healthy {
        assigned: AssignedPolicy {
            durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
            decision_model_id: None,
            sandbox_tier: SandboxTier::Firecracker,
            network_policy: NetworkPolicy::DenyAllEgress,
            registry_allowlist: Vec::new(),
            worker_count: 1,
        },
        interval_ms: 500,
        granted_until: jiff::Timestamp::constant(9, 0),
    }
}

/// Every verb with a reply of its own, and one only acknowledged, sent by the
/// client: each path answers as its verb does.
#[tokio::test]
async fn test_each_route_answers_as_its_verb() {
    let answers = healthy();
    let (plane, mut calls) = plane(move |call| json(&answers.to(Some(call.verb))));
    let run = Uuid7::parse(RUN_ID).unwrap();
    let beat = HeartbeatRequest {
        capability_report: None,
        selftest: None,
        parked: af_wire::runner::ParkedFleets::default(),
        closing: false,
        host: af_wire::runner::HostFacts::default(),
    };
    let push = MemoryPushRequest {
        fencing_token: 1,
        memory: Vec::new(),
    };
    let recall = MemoryRecallRequest {
        fencing_token: 1,
        query: Cow::Borrowed("q"),
        limit: 1,
    };

    plane.heartbeat(&beat).await.unwrap();
    plane
        .usage_report(&run, 1, 0, RequestLines::default())
        .await
        .unwrap();
    plane.load(&run).await.unwrap();
    plane.capture(&run, &push).await.unwrap();
    plane.recall(&run, &recall).await.unwrap();
    plane.me().await.unwrap();
    plane.tool_calls(&run, Bytes::new()).await.unwrap();
    plane
        .report(&crate::test_support::report_body())
        .await
        .unwrap();
    plane.folds(&run, 1, 0).await.unwrap();

    assert_routes(&drain(&mut calls));
}

/// The shared test issuer authenticates the same hybrid-only native transports as the runner.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn the_native_fixture_authenticates_both_transports()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut daemon = super::NativeDaemon::serve(
        healthy(),
        serde_json::from_str(super::RUN_JSON)?,
        async |_frame| {},
    )
    .await?;
    let endpoint = af_stream::Endpoint::parse(&daemon.url)?;
    let trust = af_stream::tls::Trust::with_roots(daemon.root());
    let stop = tokio_util::sync::CancellationToken::new();
    for transport in [af_stream::Transport::H3, af_stream::Transport::H2] {
        let connection = af_stream::Connection::connect(
            transport,
            &endpoint,
            &trust,
            &stop,
            tokio::time::Instant::now() + af_core::timing::STREAM_ANSWER_TIMEOUT,
        )
        .await?;
        assert_eq!(
            connection.key_exchange(),
            Some(af_stream::tls::KeyExchange::X25519MlKem768)
        );
        connection
            .close(tokio::time::Instant::now() + af_core::timing::STREAM_ANSWER_TIMEOUT)
            .await?;
    }
    daemon.close().await?;
    Ok(())
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn the_native_fixture_refuses_missing_and_mismatched_stream_kinds()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use af_wire::protocol::{STREAM_KIND_HEADER, StreamKind, Up};
    let mut daemon = super::NativeDaemon::serve_idle(healthy(), async |_| {}).await?;
    let endpoint = af_stream::Endpoint::parse(&daemon.url)?;
    let trust = af_stream::tls::Trust::with_roots(daemon.root());
    let stop = tokio_util::sync::CancellationToken::new();
    let deadline = tokio::time::Instant::now() + af_core::timing::STREAM_ANSWER_TIMEOUT;
    let mut conn = af_stream::Connection::connect(
        af_stream::Transport::H2,
        &endpoint,
        &trust,
        &stop,
        deadline,
    )
    .await?;

    // Missing stream-kind header -> 400.
    let (_w, body) = af_stream::Outgoing::pipe();
    let req = http::Request::builder()
        .method(http::Method::POST)
        .uri(format!("{}{}", daemon.url, af_wire::paths::RUNNER_STREAM))
        .body(body)?;
    assert_eq!(
        conn.open(req, deadline).await?.status(),
        http::StatusCode::BAD_REQUEST
    );

    // Clean EOF on Control stream.
    let (w_eof, body_eof) = af_stream::Outgoing::pipe();
    drop(w_eof);
    let req_eof = http::Request::builder()
        .method(http::Method::POST)
        .uri(format!("{}{}", daemon.url, af_wire::paths::RUNNER_STREAM))
        .header(STREAM_KIND_HEADER, StreamKind::Control.as_str())
        .body(body_eof)?;
    assert_eq!(
        conn.open(req_eof, deadline).await?.status(),
        http::StatusCode::OK
    );

    // Mismatched frame kind (Ready is Work, sent on Control) -> StreamProtocol failure.
    let (mut w_bad, body_bad) = af_stream::Outgoing::pipe();
    let req_bad = http::Request::builder()
        .method(http::Method::POST)
        .uri(format!("{}{}", daemon.url, af_wire::paths::RUNNER_STREAM))
        .header(STREAM_KIND_HEADER, StreamKind::Control.as_str())
        .body(body_bad)?;
    assert_eq!(
        conn.open(req_bad, deadline).await?.status(),
        http::StatusCode::OK
    );
    let budget = af_stream::Budget::default();
    let ready = Up::Ready {
        credits: 1,
        revision: std::num::NonZeroU64::new(1).ok_or("nz")?,
        observed_assignments: 0,
    };
    let frame = af_stream::encode(&ready, &budget, StreamKind::Control, &stop, deadline).await?;
    af_stream::write(&mut w_bad, &frame, &stop, deadline).await?;
    drop(w_bad);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let _closed = conn.close(deadline).await;
    assert!(daemon.close().await.err().is_some());
    Ok(())
}

fn assert_routes(sent: &[crate::client::Call]) {
    let healthy = healthy();
    assert_eq!(sent.len(), 9, "every request reached the daemon");
    for call in sent {
        let method = call.verb.method().http();
        assert_eq!(
            if call.path == af_wire::paths::RUNNER_STREAM {
                healthy.to(Some(call.verb))
            } else {
                healthy.reply(method.as_str(), &call.path)
            },
            healthy.to(Some(call.verb)),
            "{:?} at {}",
            call.verb,
            call.path
        );
    }
}
