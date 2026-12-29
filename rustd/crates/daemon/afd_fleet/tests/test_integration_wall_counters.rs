//! The tail's receive frame against live Postgres and NATS: an event that
//! parks is still counted, and moves no budget.
//!
//! The receive is the one frame whose counters cannot ride its own statement:
//! the insert that writes the row is what fires the counter trigger, and a
//! `RETURNING` on that insert does not see the trigger's write. So the pull
//! reads the counters after the row landed and hands them to the frame — and
//! an event that then PARKS behind a gate never closes, so that frame is the
//! only word the tail hears about it. If it carried the old count, the tile
//! would show a fleet that never received the event a human is being asked
//! about. Proven against the lane because the assignment is about the trigger's
//! timing relative to the read, which no stub reproduces.
//!
//! Named `test_integration_*` so `make test-unit` compiles and lints these without
//! needing datastores, and `make test-integration` is the only lane that
//! executes them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use af_core::id::Uuid7;
use afd_api_wire::tail::FleetCounters;
use afd_bus::{Received, Subject, Subscription};
use afd_fleet::run::Delivery;
use sqlx::Row as _;

use crate::rows::{LAPSE, Row};
use crate::seed::{Seeded, seeded};
use crate::support::Fixtures;

/// How long the tail is given to deliver a frame it was sent.
const DELIVERY_BUDGET: Duration = Duration::from_secs(5);

/// How long the tail is given to prove it has NOTHING more to say.
const SILENCE_BUDGET: Duration = Duration::from_millis(500);

/// The frame kind the receive publishes.
const EVENT_RECEIVED: &str = "turn_received";

/// A seeded fleet whose narrative log this test opens and then leaves parked.
struct Parked {
    fixtures: Fixtures,
    fleet: Uuid7,
    runner: Uuid7,
    tail: Subscription,
    counters: FleetCounters,
}

/// Runs a seeded event and records its receive, which answers the counters
/// the pull hands the frame — the row is then left open, which is what a
/// park is from the tail's point of view: nothing closes it.
async fn parked() -> Parked {
    // The runner can also claim untagged turns. A concurrent fleet creation
    // must not supply the first delivery or the redelivery under test.
    let fixtures = Fixtures::create_isolated().await;
    let Seeded {
        runners: [runner],
        fleet,
        ..
    } = seeded::<1>(&fixtures).await;
    // The stores publish on this same NATS connection, which sends the
    // subscription to the server before any later publish, so a frame
    // published afterwards cannot race the subscription.
    let tail = fixtures
        .bus()
        .subscribe(&Subject::ThreadItems(fleet.clone()))
        .await
        .expect("the tail subscribes");

    let now = fixtures.enrolled_at();
    let runs = fixtures.runs();
    let held = crate::seed::select_fleet(&runs, &runner, &fleet)
        .await
        .expect("the fleet is leasable");
    let received = held.opened.received;
    assert_eq!(received.delivery, Delivery::First);
    let counters = received
        .counters
        .expect("a first delivery carries the counters its assignment moved");
    assert_eq!(
        afd_turns::view::fleet_counters(&fixtures.database, &fleet)
            .await
            .expect("the counters read back"),
        counters,
        "the figures the receive carries are the database's"
    );
    runs.publish_received(&held, now, Some(counters)).await;

    Parked {
        fixtures,
        fleet,
        runner,
        tail,
        counters,
    }
}

/// The next frame on the tail, decoded.
async fn next_frame(tail: &mut Subscription) -> serde_json::Value {
    tokio::time::timeout(DELIVERY_BUDGET, async {
        loop {
            let Received::Message(message) = tail.recv().await.expect("the bus is up") else {
                continue;
            };
            return serde_json::from_str(&message.payload).expect("a frame is JSON");
        }
    })
    .await
    .expect("the tail delivers within budget")
}

/// The receive frame carries the count the insert moved, and
/// no completion follows it: a parked event leaves the tile showing the event
/// it counted.
#[tokio::test(flavor = "multi_thread")]
async fn a_parked_event_still_reports_its_event_count() {
    let mut run = parked().await;

    assert_eq!(
        run.counters.events_processed, 1,
        "the trigger moved the count on the insert, before any frame"
    );
    let frame = next_frame(&mut run.tail).await;
    assert_eq!(
        frame.pointer("/kind").and_then(serde_json::Value::as_str),
        Some(EVENT_RECEIVED)
    );
    assert_eq!(
        frame.pointer("/events_processed"),
        Some(&serde_json::json!(1)),
        "the frame carries the incremented count, not the one before the insert"
    );
    assert_eq!(
        frame.pointer("/budget_used_nanos"),
        Some(&serde_json::json!("0"))
    );

    // Nothing closes a parked event, so the tail hears nothing more — and in
    // particular never a `turn_complete` for it.
    let silence = tokio::time::timeout(SILENCE_BUDGET, run.tail.recv()).await;
    assert!(
        silence.is_err(),
        "a park publishes no completion, but the tail heard: {silence:?}"
    );
    run.fixtures.cleanup().await;
}

/// The park writes no usage line and moves no budget — it is
/// durably a retry, not a charge — and the row it leaves is still open.
#[tokio::test(flavor = "multi_thread")]
async fn a_parked_event_moves_no_budget() {
    let run = parked().await;
    let fleet = run.fleet.clone();
    let mut connection = run
        .fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");

    let ledger_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM billing.usage_events WHERE fleet_id = $1")
            .bind(&fleet)
            .fetch_one(&mut *connection)
            .await
            .expect("the ledger answers a count");
    assert_eq!(ledger_rows, 0, "a park charges nothing");

    let after = afd_turns::view::fleet_counters(&run.fixtures.database, &run.fleet)
        .await
        .expect("the counters read");
    assert_eq!(
        after.budget_used_nanos, 0,
        "no ledger row, so no budget moved"
    );
    assert_eq!(after, run.counters, "nothing moved since the receive");

    let status: String = sqlx::query(
        "SELECT status FROM ( \
           SELECT status, created_at FROM loops.active_turns WHERE fleet_id = $1 AND opened_at IS NOT NULL \
           UNION ALL \
           SELECT status, created_at FROM loops.done_turns WHERE fleet_id = $1 AND opened_at IS NOT NULL \
         ) t ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&fleet)
    .fetch_one(&mut *connection)
    .await
    .expect("the event row reads")
    .try_get(0)
    .expect("status is text");
    assert_eq!(
        status,
        af_core::turn::status::RECEIVED,
        "the parked row is still open — a retry, not a settled charge"
    );
    drop(connection);
    run.fixtures.cleanup().await;
}

/// A redelivery finds the row already there: it answers no counters, and the
/// pull publishes nothing for it — the tail heard the opening once.
#[tokio::test(flavor = "multi_thread")]
async fn a_redelivery_answers_no_counters_and_the_tail_stays_quiet() {
    let mut run = parked().await;
    let _opening = next_frame(&mut run.tail).await;

    // The holder stops renewing; its thread lapses and the turn is assigned
    // again, over the row the first assignment opened.
    run.fixtures
        .age(Row::Thread(&run.fleet), "run_expires_at", LAPSE)
        .await;
    let again = crate::seed::select_fleet(&run.fixtures.runs(), &run.runner, &run.fleet)
        .await
        .expect("the lapsed turn is assigned again")
        .opened
        .received;
    assert_eq!(again.delivery, Delivery::Repeat);
    assert_eq!(again.counters, None, "a redelivery carries no counters");
    // The pull publishes the opening only on a first delivery, so nothing
    // more reaches the tail.
    let silence = tokio::time::timeout(SILENCE_BUDGET, run.tail.recv()).await;
    assert!(
        silence.is_err(),
        "a redelivery publishes no frame: {silence:?}"
    );
    run.fixtures.cleanup().await;
}
