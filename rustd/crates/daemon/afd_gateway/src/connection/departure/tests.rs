//! A departed connection requests a pass at the earliest lapse of the runs it
//! held, keeps heartbeat reaping active across runner reconnect supersedes, and
//! hands off a durable `expiry_reaper` timer on replica drain.

use std::{sync::Arc, time::Duration};

use af_core::{
    clock::{self, FixedClock},
    id::Uuid7,
};
use afd_bus::wake::{Generation, Wake};
use afd_fleet::run::AssignedRun;
use jiff::Timestamp;
use tokio::sync::watch;

use super::depart;
use crate::connection::{ConnectionHandle, cache::RunCache};

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

/// The wall-clock instant every connection here ends at.
const NOW: Timestamp = Timestamp::constant(1_790_000_000, 0);

/// The finest step a deadline takes in the column and on the wire.
const ONE_MILLISECOND: Duration = Duration::from_millis(1);

fn id(index: u32) -> af_core::error::Result<Uuid7> {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{index:012x}"))
}

/// A gateway whose wall clock stands at [`NOW`], requesting passes on `wake`,
/// over a database that never answers: the silence visit's read fails and is
/// observed, so only the lapse can touch `wake`.
fn gateway(wake: &Wake) -> Result<crate::Gateway, Box<dyn std::error::Error + Send + Sync>> {
    crate::fixture::clocked(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        wake.clone(),
        Arc::new(FixedClock::at(NOW)),
    )
}

/// Holds run `index`, lapsing `after` [`NOW`].
fn hold(cache: &RunCache, index: u32, after: Duration) -> crate::Result<Uuid7> {
    let run = id(index)?;
    cache.insert(AssignedRun {
        run_id: run.clone(),
        expires_at: clock::after(NOW, after),
        target: None,
        reported: None,
    });
    Ok(run)
}

/// Whether a pass was requested since the last look; marks it seen.
fn requested(
    generations: &mut watch::Receiver<Generation>,
) -> Result<bool, watch::error::RecvError> {
    let changed = generations.has_changed()?;
    generations.borrow_and_update();
    Ok(changed)
}

/// Moves the paused clock and lets the departed connection's task run.
async fn advance(span: Duration) {
    tokio::time::advance(span).await;
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_ends_holding_live_runs_requests_a_pass_at_the_earliest_lapse()
-> TestResult {
    let wake = Wake::default();
    let gateway = gateway(&wake)?;
    let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
    let cache = RunCache::default();
    hold(&cache, 3, Duration::from_secs(20))?;
    hold(&cache, 4, Duration::from_secs(38))?;
    let cancelled = hold(&cache, 5, Duration::from_secs(10))?;
    cache.cancel(&cancelled);
    let mut generations = wake.generations();
    generations.borrow_and_update();

    depart(&gateway, &handle, &cache);
    advance(Duration::from_millis(19_999)).await;
    assert!(
        !requested(&mut generations)?,
        "no pass before earliest lapse"
    );
    advance(ONE_MILLISECOND).await;
    assert!(
        requested(&mut generations)?,
        "pass fires at the earliest (+20s) lapse rather than waiting +38s"
    );
    assert!(wake.recovery().is_some(), "the pass is a full recheck");
    advance(Duration::from_secs(600)).await;
    assert!(
        !requested(&mut generations)?,
        "the cancelled run asks for nothing"
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn connections_with_no_future_live_runs_request_no_pass() -> TestResult {
    // 1. Only a cancelled run; 2. Already-lapsed run; 3. Superseded with empty cache.
    for case in ["cancelled", "lapsed", "superseded_empty"] {
        let wake = Wake::default();
        let gateway = gateway(&wake)?;
        let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
        let cache = RunCache::default();
        match case {
            "cancelled" => {
                let cancelled = hold(&cache, 3, Duration::from_secs(30))?;
                cache.cancel(&cancelled);
            }
            "lapsed" => {
                hold(&cache, 3, Duration::ZERO)?;
            }
            _ => handle.supersede(),
        }
        let mut generations = wake.generations();
        generations.borrow_and_update();

        depart(&gateway, &handle, &cache);
        if case == "superseded_empty" {
            assert_eq!(gateway.in_flight(), 0);
        }
        advance(Duration::from_secs(600)).await;
        assert!(!requested(&mut generations)?, "{case}");
        if case == "cancelled" {
            assert!(wake.recovery().is_none());
        }
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_superseded_connection_keeps_earliest_lapse_reaper_active() -> TestResult {
    let wake = Wake::default();
    let gateway = gateway(&wake)?;
    let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
    let cache = RunCache::default();
    hold(&cache, 3, Duration::from_secs(3))?;
    hold(&cache, 4, Duration::from_secs(38))?;
    let mut generations = wake.generations();
    generations.borrow_and_update();

    handle.supersede();
    depart(&gateway, &handle, &cache);
    assert_eq!(
        gateway.in_flight(),
        1,
        "supersede retains the earliest-lapse reaper in case the runner reconnected empty"
    );
    advance(Duration::from_millis(2_999)).await;
    assert!(!requested(&mut generations)?);
    advance(ONE_MILLISECOND).await;
    assert!(
        requested(&mut generations)?,
        "earliest +3s lapse fires even after supersede"
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_connection_closed_by_a_drain_hands_off_without_blocking_shutdown() -> TestResult {
    let wake = Wake::default();
    let gateway = gateway(&wake)?;
    let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
    let cache = RunCache::default();
    hold(&cache, 3, Duration::from_secs(30))?;
    let mut generations = wake.generations();
    generations.borrow_and_update();

    handle.drain.cancel();
    depart(&gateway, &handle, &cache);
    // Handoff task runs a bounded DB upsert for `expiry_reaper` (fails fast on unreachable DB)
    // and never lingers waiting 30s on local sleep.
    gateway
        .drain(tokio::time::Instant::now() + Duration::from_secs(5))
        .await?;
    assert_eq!(gateway.in_flight(), 0);
    advance(Duration::from_secs(600)).await;
    assert!(!requested(&mut generations)?);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_replica_drain_ends_a_waiting_pass_without_waiting_for_it() -> TestResult {
    let wake = Wake::default();
    let gateway = gateway(&wake)?;
    let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
    let cache = RunCache::default();
    hold(&cache, 3, Duration::from_secs(30))?;
    let mut generations = wake.generations();
    generations.borrow_and_update();

    depart(&gateway, &handle, &cache);
    assert_eq!(
        gateway.in_flight(),
        1,
        "the departure waits in the task set"
    );
    gateway
        .drain(tokio::time::Instant::now() + Duration::from_secs(1))
        .await?;
    assert_eq!(gateway.in_flight(), 0);
    advance(Duration::from_secs(600)).await;
    assert!(
        !requested(&mut generations)?,
        "the durable expiry_reaper timer owns the pass across drain"
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn idle_connection_with_heartbeat_expiry_skips_lapse_and_handoff() -> TestResult {
    for mode in ["drain", "superseded", "normal"] {
        let wake = Wake::default();
        let gateway = gateway(&wake)?;
        let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
        *handle.heartbeat_expires_at.lock() = Some(clock::after(NOW, Duration::from_secs(10)));
        match mode {
            "drain" => handle.drain.cancel(),
            "superseded" => handle.supersede(),
            _ => {}
        }
        let cache = RunCache::default();
        let mut generations = wake.generations();
        generations.borrow_and_update();

        depart(&gateway, &handle, &cache);
        if mode != "normal" {
            assert_eq!(
                gateway.in_flight(),
                0,
                "idle {mode} departure must not arm expiry_reaper"
            );
        }
        advance(Duration::from_secs(600)).await;
        assert!(
            !requested(&mut generations)?,
            "idle {mode} departure must not schedule a lapse recheck"
        );
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn live_run_departure_picks_earlier_connection_heartbeat_expiry() -> TestResult {
    let wake = Wake::default();
    let gateway = gateway(&wake)?;
    let handle = ConnectionHandle::fixture(id(1)?, id(2)?);
    *handle.heartbeat_expires_at.lock() = Some(clock::after(NOW, Duration::from_secs(7)));
    let cache = RunCache::default();
    hold(&cache, 3, Duration::from_secs(20))?;
    let mut generations = wake.generations();
    generations.borrow_and_update();

    depart(&gateway, &handle, &cache);
    advance(Duration::from_millis(6_999)).await;
    assert!(!requested(&mut generations)?);
    advance(ONE_MILLISECOND).await;
    assert!(
        requested(&mut generations)?,
        "departure must honor min(run_expiry, conn_heartbeat_expiry)"
    );
    Ok(())
}
