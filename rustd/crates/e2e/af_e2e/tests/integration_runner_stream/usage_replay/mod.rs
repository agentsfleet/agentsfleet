//! Lost renewal answers retain independent per-run meter cursors across real native recovery.
#![cfg(target_os = "linux")]
#![expect(clippy::expect_used, reason = "integration preconditions fail loudly")]

mod fixture;
mod reads;
mod relay;

use super::recovery::proxy::FaultProxy;
use crate::{e2e::scenario, wire};
use af_core::timing::{STREAM_ANSWER_TIMEOUT, STREAM_RECOVERY_BUDGET};
use af_stream::Transport;
use af_wire::usage::RequestLines;
use afd_runner::timing::HEARTBEAT_INTERVAL;
use afr_agent::Meter;
use afr_supervisor::test_util::Session;
use agentsfleetd::supervisor::Supervisor;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Each run's lines; a renewal carries every one the daemon has not recorded.
const FIRST: usize = 525;
const SECOND: usize = 549;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renewal_batches_acknowledge_usage_independently_across_reconnect() {
    for carrier in [Transport::H2, Transport::H3] {
        let mut supervisor = Supervisor::new();
        let scene = scenario(&mut supervisor).await;
        let sibling = fixture::sibling(&scene, "Pull request review").await;
        let relay = relay::Relay::start(scene.booted.runner_stream_address).await;
        let proxy = FaultProxy::start(relay.address, carrier).await;
        let mut session = Arc::new(
            Session::connect(&fixture::config(&scene, &proxy.origin, &relay.root()))
                .await
                .expect("production native downlink"),
        );
        session.capacity(2);
        let beat = serde_json::to_vec(&wire::capable_beat()).expect("heartbeat JSON");
        session
            .heartbeat(&serde_json::from_slice(&beat).expect("heartbeat body"))
            .await
            .expect("capable heartbeat");
        let held = fixture::assignments(&session, &scene.turn_id, &sibling.1).await;
        proxy.assert_initial_carrier(carrier);
        replay(&scene, &proxy, carrier, &relay, &session, &held).await;
        Arc::get_mut(&mut session)
            .expect("renewal owners joined")
            .close()
            .await
            .expect("native cleanup");
        proxy.close().await;
        relay.close().await;
        supervisor.shutdown().await;
        crate::e2e_retire::retire_fleet(&scene.booted, &sibling.0).await;
        scene.cleanup().await;
    }
}

async fn replay(
    scene: &crate::e2e::Scenario,
    proxy: &FaultProxy,
    carrier: Transport,
    relay: &relay::Relay,
    session: &Arc<Session>,
    held: &[fixture::Held; 2],
) {
    let meters = [fixture::meter(FIRST, 100), fixture::meter(SECOND, 200)];
    // Start the sibling at a different cursor using a real acknowledged renewal.
    let prefix = RequestLines(meters[1].unrecorded().0.into_iter().take(8).collect());
    let warm = session
        .usage_report(&held[1].run, held[1].fence, 7, prefix)
        .await
        .expect("warm sibling cursor");
    assert_eq!(warm.recorded_through, Some(7));
    meters[1].recorded_through(7);
    let before = reads::owner(scene).await;
    let before_connections = proxy.connections(carrier);
    relay.lose_next_renewals(2);
    let stop = CancellationToken::new();
    let _stop_on_exit = stop.clone().drop_guard();
    let jobs = fixture::keep(session, held, &meters, &stop);
    reads::wait_lines(scene, held, [FIRST, SECOND]).await;
    assert_eq!(
        [meters[0].backlog(), meters[1].backlog()],
        [FIRST, SECOND - 8],
        "committed answers were lost before meters advanced"
    );
    relay.lost(2).await;
    relay.resume();
    reads::reconnected(proxy, carrier, before_connections).await;
    assert_eq!(
        reads::owner(scene).await,
        before,
        "reconnecting before heartbeat expiry reuses the host connection heartbeat"
    );
    acknowledged(&meters).await;
    stop.cancel();
    for job in jobs {
        job.await.expect("renewal owner joins");
    }
    final_reports(session, held, &meters).await;
    reads::settled(scene, held, [FIRST, SECOND]).await;
}

async fn final_reports(session: &Session, held: &[fixture::Held; 2], meters: &[Arc<Meter>; 2]) {
    let mut first = wire::report_body(held[0].run.as_str(), &held[0].event, held[0].fence);
    let mut second = wire::report_body(held[1].run.as_str(), &held[1].event, held[1].fence);
    (*first
        .pointer_mut("/requests")
        .expect("native response field")) =
        serde_json::to_value(meters[0].unrecorded()).expect("first residual usage");
    (*second
        .pointer_mut("/requests")
        .expect("native response field")) =
        serde_json::to_value(meters[1].unrecorded()).expect("second residual usage");
    for body in [first, second] {
        let bytes = serde_json::to_vec(&body).expect("current report bytes");
        for _ in 0..2 {
            assert!(
                session
                    .report(&bytes)
                    .await
                    .expect("final native report")
                    .ok
            );
        }
    }
}

async fn acknowledged(meters: &[Arc<Meter>; 2]) {
    tokio::time::timeout(
        STREAM_ANSWER_TIMEOUT + STREAM_RECOVERY_BUDGET + HEARTBEAT_INTERVAL,
        async {
            loop {
                if [meters[0].backlog(), meters[1].backlog()] == [0, 0] {
                    return;
                }
                tokio::task::yield_now().await;
            }
        },
    )
    .await
    .expect("each run acknowledges its own highest saved sequence after replay");
}
