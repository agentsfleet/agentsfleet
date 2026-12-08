//! Reconnection wakes the host heartbeat loop before live attempts self-fence.

use super::RenewalPeer;
use crate::{
    client::{ControlPlane, HttpRunnerApi},
    config::Config,
    renew::Renewal,
    test_support::{FENCING, GRANT, ROUND},
};
use af_core::{clock::FixedClock, env::MapEnv, id::Uuid7, timing::STREAM_ANSWER_TIMEOUT};
use futures_util::poll;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

#[tokio::test(start_paused = true)]
async fn reconnect_beats_before_the_next_periodic_tick() -> crate::Result<()> {
    recovered(Duration::from_secs(17), Duration::from_secs(2)).await
}

#[tokio::test(start_paused = true)]
async fn republishing_the_same_connection_does_not_trigger_an_extra_beat() -> crate::Result<()> {
    let (handle, peer) = RenewalPeer::new();
    let registry = Arc::clone(&handle.renewing);
    let run = Uuid7::parse(crate::test_util::RUN_ID)?;
    let _held = registry.register(&run, Instant::now() + GRANT)?;
    let stop = CancellationToken::new();
    let renewing = registry.run(&handle, stop.clone());
    tokio::pin!(renewing);
    assert!(poll!(&mut renewing).is_pending());
    peer.current.send_replace(Some(Arc::clone(&peer.sender)));
    assert!(poll!(&mut renewing).is_pending());
    assert!(
        tokio::time::timeout(Duration::ZERO, registry.beats().notified())
            .await
            .is_err(),
        "republishing the same Arc sender must not fire an extra beat"
    );
    tokio::time::advance(ROUND).await;
    assert!(poll!(&mut renewing).is_pending());
    assert!(
        tokio::time::timeout(Duration::ZERO, registry.beats().notified())
            .await
            .is_ok(),
        "the ordinary heartbeat tick still runs"
    );
    stop.cancel();
    renewing.await
}

#[tokio::test(start_paused = true)]
async fn the_full_recovery_and_answer_budgets_preserve_running_work() -> crate::Result<()> {
    let connected = ROUND + STREAM_ANSWER_TIMEOUT + af_core::timing::STREAM_RECOVERY_BUDGET;
    recovered(connected, STREAM_ANSWER_TIMEOUT).await
}

async fn recovered(connected: Duration, answer_delay: Duration) -> crate::Result<()> {
    let (handle, old) = RenewalPeer::new();
    let plane = control_plane(handle.clone())?;
    let run = Uuid7::parse(crate::test_util::RUN_ID)?;
    let clock = FixedClock::at(jiff::Timestamp::UNIX_EPOCH);
    let meter = Arc::new(afr_agent::Meter::default());
    let grant = af_core::clock::after(jiff::Timestamp::UNIX_EPOCH, GRANT);
    let keeping = Renewal::new(&plane, &run, FENCING, grant, &clock, &meter).keep();
    let stop = CancellationToken::new();
    let registry = Arc::clone(&handle.renewing);
    let renewing = registry.run(&handle, stop.clone());
    tokio::pin!(keeping, renewing);
    assert!(poll!(&mut keeping).is_pending());
    assert!(poll!(&mut renewing).is_pending());

    let started = Instant::now();
    tokio::time::advance(ROUND).await;
    assert!(poll!(&mut renewing).is_pending());
    assert!(
        tokio::time::timeout(Duration::ZERO, registry.beats().notified())
            .await
            .is_ok()
    );
    tokio::time::advance(STREAM_ANSWER_TIMEOUT).await;
    assert!(poll!(&mut renewing).is_pending());
    old.sender.stop.cancel();
    old.sender.requests.close();
    old.current.send_replace(None);

    tokio::time::advance(connected.saturating_sub(started.elapsed())).await;
    assert!(poll!(&mut renewing).is_pending());
    let (_, replacement) = RenewalPeer::new();
    old.current
        .send_replace(Some(Arc::clone(&replacement.sender)));
    assert!(poll!(&mut renewing).is_pending());
    assert!(
        tokio::time::timeout(Duration::ZERO, registry.beats().notified())
            .await
            .is_ok(),
        "reconnect must wake heartbeat loop without waiting for another periodic tick"
    );

    tokio::time::advance(answer_delay).await;
    assert!(
        poll!(&mut keeping).is_pending(),
        "a permitted recovery must leave the complete answer budget before self-fence"
    );
    registry.extend_host_lease(jiff::Timestamp::constant(120, 0));
    assert!(poll!(&mut renewing).is_pending());
    assert!(poll!(&mut keeping).is_pending());
    stop.cancel();
    renewing.await?;
    Ok(())
}

fn control_plane(handle: crate::uplink::StreamHandle) -> crate::Result<ControlPlane> {
    let config = Config::from_env(&MapEnv::from_pairs([
        (crate::config::ENV_API_URL, "http://127.0.0.1:1"),
        (crate::config::ENV_STREAM_URL, "https://localhost:4443"),
        (crate::config::ENV_RUNNER_TOKEN, "agt_r_fixture"),
    ]))?;
    Ok(ControlPlane::new(
        Box::new(HttpRunnerApi::new(&config)?),
        handle,
    ))
}
