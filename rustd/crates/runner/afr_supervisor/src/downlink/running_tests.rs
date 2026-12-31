#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use afr_engine::{AdmissionBound, Overcommitted};

use super::Running;
use crate::test_support::RUN_ID;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// The credits the next ready frame offers, as the wire carries them.
fn credits(running: &Running) -> Option<u64> {
    let frame = serde_json::to_value(running.ready().unwrap()).unwrap();
    frame.get("credits").and_then(serde_json::Value::as_u64)
}

#[test]
fn test_credits_stop_at_the_overcommitted_memory_bound() {
    let sandbox = NonZeroU64::new(2 * GIB + 16 * MIB).unwrap();
    let image = NonZeroU64::new(10 * GIB).unwrap();
    // 400 GiB free at 8 to 1 admits 320 workspaces of 10 GiB; 40 GiB, 32.
    let bound = |ratio, disk_free| {
        AdmissionBound::lesser(
            Overcommitted::of(28 * GIB, ratio, sandbox),
            Overcommitted::of(disk_free, 8, image),
        )
    };
    let running = Running::default();

    let overcommitted = bound(4, 400 * GIB);
    running.capacity(64, Some(overcommitted));
    assert_eq!(overcommitted.sandboxes_max, 55);
    assert_eq!(credits(&running), Some(55));

    let exact = bound(1, 400 * GIB);
    running.capacity(64, Some(exact));
    assert_eq!(exact.sandboxes_max, 13);
    assert_eq!(credits(&running), Some(13));

    running.capacity(64, Some(bound(4, 40 * GIB)));
    assert_eq!(credits(&running), Some(32), "disk admits fewer than memory");

    running.capacity(8, Some(overcommitted));
    assert_eq!(credits(&running), Some(8), "fewer workers than the bound");
    running.capacity(64, None);
    assert_eq!(credits(&running), Some(64), "no bound, the workers");
}

#[test]
fn only_a_daemon_stop_marks_a_run_stopped() {
    let running = Arc::new(Running::default());
    let run = Uuid7::parse(RUN_ID).unwrap();
    let registration = running.assign(run.clone(), false).unwrap();

    assert!(running.cancel(&run, false));
    assert!(registration.stop.is_cancelled());
    assert!(!running.stopped(&run), "a plain cancel is not a Stop");

    assert!(running.cancel(&run, true));
    assert!(running.stopped(&run));

    drop(registration);
    assert!(
        !running.stopped(&run),
        "the mark leaves with its registration"
    );
    assert!(!running.cancel(&run, true), "no run is registered any more");
    assert!(
        !running.stopped(&run),
        "an unregistered run is never marked"
    );
}

#[test]
fn cancel_all_trips_every_run_and_stops_none() {
    let running = Arc::new(Running::default());
    let run = Uuid7::parse(RUN_ID).unwrap();
    let registration = running.assign(run.clone(), false).unwrap();
    running.cancel_all();
    assert!(registration.stop.is_cancelled());
    assert!(!running.stopped(&run));
}

#[test]
fn early_fold_waits_carried_into_assign_and_taken_once() {
    let running = Arc::new(Running::default());
    let run = Uuid7::parse(RUN_ID).unwrap();
    running.mark_inbox_ready(&run);
    let _registration = running.assign(run.clone(), false).unwrap();
    assert!(running.take_fold_waits(&run));
    assert!(!running.take_fold_waits(&run));
}

#[tokio::test]
async fn wait_inbox_ready_wakes_on_mark_inbox_ready() {
    let running = Arc::new(Running::default());
    let run = Uuid7::parse(RUN_ID).unwrap();
    let _registration = running.assign(run.clone(), false).unwrap();
    let notify_running = Arc::clone(&running);
    let notify_run = run.clone();
    let waiter = tokio::spawn(async move {
        notify_running.wait_inbox_ready(&notify_run).await;
    });
    tokio::task::yield_now().await;
    running.mark_inbox_ready(&run);
    tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .unwrap()
        .unwrap();
    assert!(running.take_fold_waits(&run));
}

// Value: protects=only worker-owned frames resume after transport loss;
// fails_when=Hello keeps a lost queued run alive or discards a claimed run;
// seam=registration, worker pickup and reconnect all use the same state.
#[test]
fn reconnect_lists_claimed_work_and_leaves_old_queued_frames_behind() {
    let running = Arc::new(Running::default());
    let session = tokio_util::sync::CancellationToken::new();
    let run = Uuid7::parse(RUN_ID).unwrap();
    let active = running.assign(run.clone(), false).unwrap();
    assert!(active.begin(&session));
    let queued = running
        .assign(
            Uuid7::parse("019f0000-0000-7000-8000-000000000002").unwrap(),
            false,
        )
        .unwrap();
    assert_eq!(running.snapshot().len(), 2);
    assert_eq!(running.reconnecting(), vec![run.clone()]);
    assert!(!queued.begin(&session));
    session.cancel();
    assert_eq!(running.reconnecting(), vec![run]);
    assert!(!queued.begin(&session));
    drop(queued);
    drop(active);
    assert_eq!(running.reconnecting(), Vec::<Uuid7>::new());
}
