//! Successful settlement need not retain the runner's parked sandbox.

#![expect(clippy::unwrap_used, reason = "a failed fixture fails the test")]

use super::tests::{parking_rig, settled};
use crate::client::Verb;
use crate::test_support::{Behaviour, FLEET_ID, FakeEngine, RUN_ID, json, payload};

#[tokio::test(start_paused = true)]
async fn a_successful_report_without_an_accepted_park_discards_the_exact_park() {
    let (rig, counted) = parking_rig(
        |call| (call.verb == Verb::Report).then(|| json(&serde_json::json!({"ok":true}))),
        FakeEngine::default(),
        Behaviour::Answer,
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    assert_eq!(
        rig.lessee.parks.fleets().await,
        Vec::<af_core::id::Uuid7>::new()
    );
    settled(&rig).await;
    assert_eq!(counted.read().3, 1, "the declined park is torn down");
}

#[tokio::test(start_paused = true)]
async fn a_park_receipt_for_a_different_attempt_cannot_keep_the_park() {
    let (rig, counted) = parking_rig(
        |call| {
            (call.verb == Verb::Report).then(|| {
                json(&serde_json::json!({
                    "ok":true, "park":{"run_id":FLEET_ID,"fencing_token":999,
                        "expires_at":"2099-01-01T00:00:00Z"}
                }))
            })
        },
        FakeEngine::default(),
        Behaviour::Answer,
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    assert_eq!(
        rig.lessee.parks.fleets().await,
        Vec::<af_core::id::Uuid7>::new()
    );
    settled(&rig).await;
    assert_eq!(counted.read().3, 1);
}

#[tokio::test(start_paused = true)]
async fn a_matching_receipt_cannot_extend_the_requested_park() {
    let (rig, counted) = parking_rig(
        |call| {
            (call.verb == Verb::Report).then(|| {
                let body: serde_json::Value =
                    serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
                json(&serde_json::json!({"ok": true, "park": {
                    "run_id": body.get("run_id").unwrap(),
                    "fencing_token": body.get("fencing_token").unwrap(),
                    "expires_at": "2099-01-01T00:00:00Z"
                }}))
            })
        },
        FakeEngine::default(),
        Behaviour::Answer,
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    assert_eq!(
        rig.lessee.parks.fleets().await,
        Vec::<af_core::id::Uuid7>::new()
    );
    settled(&rig).await;
    assert_eq!(counted.read().3, 1);
}

/// The report landed before the acknowledgement was lost. Its retry sees
/// no receipt once a same-runner claim changes the fence or consumes the row.
#[tokio::test(start_paused = true)]
async fn a_replay_without_a_receipt_preserves_the_assigned_handoff() {
    use super::tests::{NEXT_RUN_ID, resumed};
    use crate::test_support::Answer;
    use std::sync::atomic::{AtomicUsize, Ordering};

    for assigned in [false, true] {
        let attempts = AtomicUsize::new(0);
        let (rig, counted) = parking_rig(
            move |call| {
                if call.verb != Verb::Report {
                    return None;
                }
                match attempts.fetch_add(1, Ordering::SeqCst) {
                    0 => Some(Answer::Stall),
                    1 => Some(json(&serde_json::json!({"ok":true}))),
                    _ => None,
                }
            },
            FakeEngine::default(),
            Behaviour::Answer,
        );
        rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
        let parks = &rig.lessee.parks;
        let listed = parks.snapshot().await;
        assert_eq!(listed.len(), 1);
        if assigned {
            rig.run(&resumed(NEXT_RUN_ID, FLEET_ID)).await.unwrap();
            assert_eq!(counted.read(), (1, 2, 1, 0));
        } else {
            parks.inactive(&listed, af_core::id::Uuid7::parse(FLEET_ID).unwrap());
            assert_eq!(parks.fleets().await, Vec::<af_core::id::Uuid7>::new());
        }
        settled(&rig).await;
        assert_eq!(counted.read().3, 1);
    }
}

/// Without either a handoff or a policy release, a missing receipt only
/// buys the default host lifetime, even if the local park requested a day.
#[tokio::test(start_paused = true)]
async fn an_unconfirmed_park_expires_at_the_reconciliation_deadline() {
    use crate::parks::Parks;
    use crate::test_support::{Answer, FakeAgent, Rig, daemon};
    use af_core::clock::FixedClock;
    use af_core::timing::HOST_HEARTBEAT_TTL;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let clock = FixedClock::at(jiff::Timestamp::UNIX_EPOCH);
    let parks = Parks::start(Arc::new(clock.clone()));
    parks.resize(2);
    let engine = FakeEngine::default();
    let counted = super::tests::Counted::of(&engine);
    let first = AtomicBool::new(true);
    let rig = Rig::with_parks(
        daemon(move |call| {
            (call.verb == Verb::Report).then(|| {
                if first.swap(false, Ordering::SeqCst) {
                    Answer::Stall
                } else {
                    json(&serde_json::json!({"ok":true}))
                }
            })
        }),
        engine,
        FakeAgent::new(Behaviour::Answer),
        parks,
    );
    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let tick = Duration::from_millis(1);
    clock.advance(HOST_HEARTBEAT_TTL.saturating_sub(tick));
    assert_eq!(rig.lessee.parks.fleets().await.len(), 1);
    assert_eq!(counted.read().3, 0);
    clock.advance(tick);
    assert_eq!(
        rig.lessee.parks.fleets().await,
        Vec::<af_core::id::Uuid7>::new()
    );
    settled(&rig).await;
    assert_eq!(counted.read().3, 1);
}
