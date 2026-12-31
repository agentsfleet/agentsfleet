//! Pushed assignments use available workers without polling, including during another report retry.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use af_core::id::Uuid7;
use af_stream::{Budget, MemoryLimits};
use af_wire::{
    protocol::{Down, StreamKind},
    run::TaggedRun,
};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::serve;
use crate::{
    client::Verb,
    downlink::{Assigned, policy::Assignment},
    test_support::{
        Answer, Behaviour, FLEET_ID, FakeAgent, FakeEngine, Rig, bounded, daemon, payload,
    },
};

const FIRST: &str = "01890a5d-ac96-774b-bcce-b302099a8060";
const SECOND: &str = "01890a5d-ac96-774b-bcce-b302099a8061";
const OTHER_FLEET: &str = "01890a5d-ac96-774b-bcce-b302099a8062";

type TestResult<T = ()> = crate::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn assigned(workers: u32) -> Assignment {
    Assignment {
        workers,
        ..Assignment::initial()
    }
}

fn rig() -> Rig {
    Rig::new(
        daemon(|_| None),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    )
}

async fn assign(rig: &Rig, id: &str, fleet: &str) -> TestResult<Assigned> {
    let (budget, _) = Budget::duplex(MemoryLimits::default());
    let session = CancellationToken::new();
    let message: Down<'_> = Down::Run {
        run: TaggedRun::Fleet(Box::new(payload(id, fleet))),
    };
    let frame = af_stream::encode(
        &message,
        &budget,
        StreamKind::Work,
        &session,
        Instant::now() + Duration::from_secs(5),
    )
    .await?;
    let registration = rig
        .lessee
        .plane
        .stream
        .running
        .assign(Uuid7::parse(id)?, false)?;
    Ok(Assigned {
        frame,
        registration,
        session,
    })
}

// Value: protects=the live session fixture observes only work a worker owns;
// fails_when=an obsolete queued frame survives a reconnect or holds a slot;
// seam=worker registration and the session's assignment receiver.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn session_skips_an_abandoned_frame_and_claims_the_live_one() -> TestResult {
    use crate::test_util::Session;
    let rig = rig();
    let running = &rig.lessee.plane.stream.running;
    let (send, mut receive) = mpsc::unbounded_channel();
    send.send(assign(&rig, FIRST, FLEET_ID).await?)?;
    assert_eq!(running.reconnecting(), Vec::<Uuid7>::new());
    send.send(assign(&rig, SECOND, OTHER_FLEET).await?)?;
    drop(send);
    let live = Session::receive(&mut receive).await?;
    let second = Uuid7::parse(SECOND)?;
    assert_eq!(live.registration.run, second);
    assert_eq!(running.snapshot(), vec![second.clone()]);
    assert_eq!(running.reconnecting(), vec![second]);
    let closed = Session::receive(&mut receive).await;
    assert!(
        closed.is_err_and(|error| error.code() == af_core::error_code::RUN_STREAM_DISCONNECTED)
    );
    drop(live);
    assert_eq!(running.snapshot(), Vec::<Uuid7>::new());
    Ok(())
}

async fn until(count: &AtomicUsize, minimum: usize) {
    bounded("worker execution", async {
        while count.load(Ordering::SeqCst) < minimum {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test]
async fn idle_workers_make_no_requests() -> TestResult {
    let mut rig = rig();
    let (_assignment, watching) = watch::channel(assigned(4));
    let (_assignments, assigned) = mpsc::unbounded_channel();
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned));
    tokio::time::sleep(Duration::from_millis(20)).await;
    rig.shutdown.cancel();
    bounded("idle pool shutdown", pool).await?;
    assert_eq!(rig.runs.load(Ordering::SeqCst), 0);
    assert_eq!(rig.calls().len(), 0);
    Ok(())
}

#[tokio::test]
async fn two_free_workers_start_distinct_fleets() -> TestResult {
    let rig = rig();
    let (_assignment, watching) = watch::channel(assigned(2));
    let (assignments, assigned) = mpsc::unbounded_channel();
    assignments.send(assign(&rig, FIRST, FLEET_ID).await?)?;
    assignments.send(assign(&rig, SECOND, OTHER_FLEET).await?)?;
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned));
    until(&rig.runs, 2).await;
    rig.shutdown.cancel();
    bounded("two-worker pool shutdown", pool).await?;
    assert_eq!(rig.runs.load(Ordering::SeqCst), 2);
    assert_eq!(rig.peak.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn a_free_worker_takes_b_while_a_waits_for_its_report_acknowledgement() -> TestResult {
    let mut rig = Rig::new(
        daemon(|call| {
            if call.verb != Verb::Report {
                return None;
            }
            let Some(body) = call.body.as_ref() else {
                return Some(Answer::Fail(crate::error::config(
                    "a report needs its body",
                )));
            };
            let report: serde_json::Value = match af_core::json::object_from_slice(body) {
                Ok(report) => report,
                Err(source) => {
                    return Some(Answer::Fail(crate::error::malformed(Verb::Report)(source)));
                }
            };
            (report.get("run_id").and_then(serde_json::Value::as_str) == Some(FIRST))
                .then_some(Answer::Stall)
        }),
        FakeEngine::default(),
        FakeAgent::new(Behaviour::Answer),
    );
    let (_assignment, watching) = watch::channel(assigned(2));
    let (assignments, assigned) = mpsc::unbounded_channel();
    assignments.send(assign(&rig, FIRST, FLEET_ID).await?)?;
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned));
    wait_for_report(&mut rig.calls).await?;
    assignments.send(assign(&rig, SECOND, OTHER_FLEET).await?)?;
    until(&rig.runs, 2).await;
    assert!(
        rig.lessee
            .plane
            .stream
            .running
            .snapshot()
            .contains(&Uuid7::parse(FIRST)?),
        "A's pending report did not stop B from starting on the free worker"
    );
    rig.lessee.halt.stop();
    bounded("reporting pool shutdown", pool).await?;
    Ok(())
}

#[tokio::test]
async fn assignments_for_one_fleet_keep_the_existing_turn_order() -> TestResult {
    let rig = rig();
    let (_assignment, watching) = watch::channel(assigned(2));
    let (assignments, assigned) = mpsc::unbounded_channel();
    assignments.send(assign(&rig, FIRST, FLEET_ID).await?)?;
    assignments.send(assign(&rig, SECOND, FLEET_ID).await?)?;
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned));
    until(&rig.runs, 2).await;
    rig.shutdown.cancel();
    bounded("ordered pool shutdown", pool).await?;
    assert_eq!(rig.peak.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn cancellation_before_execution_releases_the_registration_without_running() -> TestResult {
    let rig = rig();
    let (_assignment, watching) = watch::channel(assigned(1));
    let (assignments, assigned) = mpsc::unbounded_channel();
    let cancelled = assign(&rig, FIRST, FLEET_ID).await?;
    cancelled.registration.stop.cancel();
    assignments.send(cancelled)?;
    drop(assignments);
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned));
    bounded("cancelled assignment removal", async {
        while !rig.lessee.plane.stream.running.snapshot().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    rig.shutdown.cancel();
    bounded("cancelled pool shutdown", pool).await?;
    assert_eq!(rig.runs.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn unread_assignments_from_a_disconnected_session_are_not_executed() -> TestResult {
    let rig = rig();
    let (_assignment, watching) = watch::channel(assigned(1));
    let (assignments, assigned) = mpsc::unbounded_channel();
    let stale = assign(&rig, FIRST, FLEET_ID).await?;
    stale.session.cancel();
    assignments.send(stale)?;
    drop(assignments);
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned));
    bounded("stale assignment removal", async {
        while !rig.lessee.plane.stream.running.snapshot().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    rig.shutdown.cancel();
    bounded("stale pool shutdown", pool).await?;
    assert_eq!(rig.runs.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn workers_wait_when_zero_and_refuse_non_run_frames() -> TestResult {
    let rig = rig();
    let (tx, watching) = watch::channel(assigned(0));
    let (assignments, assigned_rx) = mpsc::unbounded_channel();
    let pool = tokio::spawn(serve(Arc::clone(&rig.lessee), watching, assigned_rx));
    tokio::time::sleep(Duration::from_millis(15)).await;
    let (budget, _) = Budget::duplex(MemoryLimits::default());
    let session = CancellationToken::new();
    let non_run = af_stream::encode(
        &Down::Pong {
            request_id: std::num::NonZeroU64::new(1).ok_or("non-zero")?,
        },
        &budget,
        StreamKind::Work,
        &session,
        Instant::now() + Duration::from_secs(5),
    )
    .await?;
    let registration = rig
        .lessee
        .plane
        .stream
        .running
        .assign(Uuid7::parse(FIRST)?, false)?;
    assignments.send(Assigned {
        frame: non_run,
        registration,
        session,
    })?;
    tx.send(assigned(1))?;
    tokio::time::sleep(Duration::from_millis(25)).await;
    drop(tx);
    rig.shutdown.cancel();
    bounded("non-run pool shutdown", pool).await?;
    assert_eq!(rig.runs.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn zero_worker_pool_exits_on_watch_close_or_shutdown_and_finish_logs_coordinator_panic()
-> TestResult {
    let rig1 = rig();
    let (tx1, watching1) = watch::channel(assigned(0));
    let (_a1, rx1) = mpsc::unbounded_channel();
    let pool1 = tokio::spawn(serve(Arc::clone(&rig1.lessee), watching1, rx1));
    tokio::time::sleep(Duration::from_millis(15)).await;
    drop(tx1);
    bounded("watch close exits workers", pool1).await?;

    let rig2 = rig();
    let (_tx2, watching2) = watch::channel(assigned(0));
    let (_a2, rx2) = mpsc::unbounded_channel();
    let pool2 = tokio::spawn(serve(Arc::clone(&rig2.lessee), watching2, rx2));
    tokio::time::sleep(Duration::from_millis(15)).await;
    rig2.shutdown.cancel();
    bounded("shutdown exits parked workers", pool2).await?;

    let rig3 = rig();
    let (turns, _) = super::FleetTurns::start();
    let aborted = tokio::spawn(std::future::pending::<()>());
    aborted.abort();
    let mut workers = tokio::task::JoinSet::new();
    super::finish_pool(&rig3.lessee, turns, aborted, &mut workers).await;
    Ok(())
}

async fn wait_for_report(calls: &mut crate::test_support::Calls) -> TestResult {
    bounded("A's report submission", async {
        loop {
            let call = calls
                .recv()
                .await
                .ok_or("the call log closed before A reported")?;
            if call.verb == Verb::Report {
                return Ok::<(), Box<dyn std::error::Error + Send + Sync>>(());
            }
        }
    })
    .await
}
