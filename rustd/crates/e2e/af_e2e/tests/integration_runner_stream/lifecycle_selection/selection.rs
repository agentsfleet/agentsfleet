//! Restored UDP is used only after a healthy HTTP/2 session ends normally.

use super::{heartbeat, owner, relay::Relay, session};
use crate::integration_runner_stream::RECOVERY_SLACK;
use af_core::timing::STREAM_RECOVERY_BUDGET;
use afd_runner::timing::HEARTBEAT_INTERVAL;
use afr_supervisor::test_util::{HTTP3_SKIP, Session};
use agentsfleetd::supervisor::Supervisor;
use tokio::time::Instant;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http3_is_reselected_only_when_the_http2_session_ends() {
    let mut supervisor = Supervisor::new();
    let scene = crate::e2e::scenario(&mut supervisor).await;
    let relay = Relay::start(scene.booted.runner_stream_address, false).await;
    let mut runner = session(&scene, &relay.origin, None).await;
    heartbeat(&runner).await.expect("initial HTTP/2 heartbeat");
    let first = owner(&scene).await;
    assert_eq!(relay.connections(), (1, 0));
    // Let the expired QUIC attempt finish cleanup before opening the UDP path.
    tokio::time::sleep(HEARTBEAT_INTERVAL / 2).await;
    relay.enable_udp();
    hold_healthy_http2(&scene, &runner, &relay, &first).await;
    relay.end_tcp();
    reconnect_heartbeat(&scene, &runner, &relay).await;
    assert_eq!(
        owner(&scene).await,
        first,
        "reconnecting within the recovery budget reuses the live host-connection lease"
    );
    assert_eq!(
        relay.connections(),
        (1, 1),
        "the next session selected HTTP/3 without another TCP connection"
    );
    runner.close().await.expect("downlink joins");
    relay.close().await;
    supervisor.shutdown().await;
    scene.cleanup().await;
}

async fn hold_healthy_http2(
    scene: &crate::e2e::Scenario,
    runner: &Session,
    relay: &Relay,
    first: &af_core::id::Uuid7,
) {
    // Past the HTTP/3 skip window, so the reconnect after this session tries HTTP/3.
    let began = Instant::now();
    while began.elapsed() < HTTP3_SKIP {
        tokio::time::sleep(HEARTBEAT_INTERVAL / 2).await;
        heartbeat(runner)
            .await
            .expect("healthy HTTP/2 session continues after UDP returns");
        assert_eq!(&owner(scene).await, first);
        assert_eq!(
            relay.connections(),
            (1, 0),
            "a healthy session cannot hot-switch or launch an upgrade probe"
        );
    }
}

#[expect(
    clippy::panic,
    reason = "a terminal refusal must fail this recovery test"
)]
async fn reconnect_heartbeat(
    scene: &crate::e2e::Scenario,
    runner: &Session,
    relay: &Relay,
) {
    tokio::time::timeout(RECOVERY_SLACK + STREAM_RECOVERY_BUDGET, async {
        loop {
            match heartbeat(runner).await {
                Ok(_) if relay.connections() == (1, 1) => {
                    let _ = owner(scene).await;
                    return;
                }
                Ok(_) => tokio::task::yield_now().await,
                Err(error) if error.is_retryable() => tokio::task::yield_now().await,
                Err(error) => panic!("normal connection loss became terminal: {error}"),
            }
        }
    })
    .await
    .expect("fresh HTTP/3 session recovers within its complete budget");
}
