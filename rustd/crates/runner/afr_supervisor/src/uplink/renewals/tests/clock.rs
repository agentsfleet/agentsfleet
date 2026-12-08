//! The runner's host heartbeat clock on a paused runtime: when each round falls
//! and how connection changes and disconnects move the next beat.

use std::{sync::Arc, time::Duration};

use af_core::id::Uuid7;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{super::Renewals, RenewalPeer};

const TEN: Duration = Duration::from_secs(10);
const SEVEN: Duration = Duration::from_secs(7);
const FIVE: Duration = af_core::timing::STREAM_ANSWER_TIMEOUT;

async fn beat_waiting(registry: &Renewals) -> bool {
    tokio::time::timeout(Duration::ZERO, registry.beats().notified())
        .await
        .is_ok()
}

fn held(registry: &Arc<Renewals>) -> crate::Result<super::super::Registration> {
    let run = Uuid7::parse(crate::test_util::RUN_ID)?;
    registry.register(&run, Instant::now() + Duration::from_secs(60))
}

#[tokio::test(start_paused = true)]
async fn each_round_wakes_the_beat_and_a_new_connection_brings_its_interval() -> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let (handle, mut peer) = RenewalPeer::new();
    let _held = held(&registry)?;
    let started = Instant::now();
    let stop = CancellationToken::new();
    let running = registry.run(&handle, stop.clone());
    let observed = async {
        registry.beats().notified().await;
        assert_eq!(started.elapsed(), TEN, "the first round is one interval in");
        tokio::time::sleep_until(started + TEN + FIVE).await;
        peer.reconnect(SEVEN);
        registry.beats().notified().await;
        assert_eq!(
            started.elapsed(),
            TEN + FIVE,
            "a new connection beats at once"
        );
        registry.beats().notified().await;
        assert_eq!(
            started.elapsed(),
            TEN + FIVE + SEVEN,
            "then at the interval its welcome announced"
        );
        stop.cancel();
        Ok::<(), crate::Error>(())
    };
    let (ran, observed) = tokio::join!(running, observed);
    ran?;
    observed
}

#[tokio::test(start_paused = true)]
async fn no_round_fires_while_disconnected_and_a_reconnect_rounds_at_once() -> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let (handle, mut peer) = RenewalPeer::new();
    let _held = held(&registry)?;
    let started = Instant::now();
    let stop = CancellationToken::new();
    let running = registry.run(&handle, stop.clone());
    let observed = async {
        registry.beats().notified().await;
        assert_eq!(started.elapsed(), TEN, "the first round is one interval in");
        peer.disconnect();
        tokio::time::sleep_until(started + TEN * 4).await;
        assert!(
            !beat_waiting(&registry).await,
            "no round fired while disconnected"
        );
        peer.reconnect(TEN);
        registry.beats().notified().await;
        assert_eq!(
            started.elapsed(),
            TEN * 4,
            "the new connection beats at once"
        );
        stop.cancel();
        Ok::<(), crate::Error>(())
    };
    let (ran, observed) = tokio::join!(running, observed);
    ran?;
    observed
}

#[tokio::test(start_paused = true)]
async fn an_idle_round_beats_alone_and_a_waiting_beat_is_stored_once() -> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let (handle, _peer) = RenewalPeer::new();
    let stop = CancellationToken::new();
    let running = tokio::spawn({
        let registry = Arc::clone(&registry);
        let stop = stop.clone();
        async move { registry.run(&handle, stop).await }
    });
    tokio::time::sleep(TEN * 2 + Duration::from_millis(1)).await;
    assert!(beat_waiting(&registry).await, "the rounds woke the beat");
    assert!(
        !beat_waiting(&registry).await,
        "two rounds nobody took leave one beat, not two"
    );
    stop.cancel();
    running.await.map_err(crate::error::stream_protocol)??;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn consecutive_rounds_wake_on_schedule() -> crate::Result<()> {
    let registry = Arc::new(Renewals::default());
    let (handle, _peer) = RenewalPeer::new();
    let _held = held(&registry)?;
    let started = Instant::now();
    let stop = CancellationToken::new();
    let running = registry.run(&handle, stop.clone());
    let observed = async {
        for round in 1..=3_u32 {
            registry.beats().notified().await;
            assert_eq!(
                started.elapsed(),
                TEN * round,
                "round {round} beats on time"
            );
        }
        stop.cancel();
        Ok::<(), crate::Error>(())
    };
    let (ran, observed) = tokio::join!(running, observed);
    ran?;
    observed
}
