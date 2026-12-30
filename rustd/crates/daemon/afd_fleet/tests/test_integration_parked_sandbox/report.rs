//! A park as a runner reports it: the wire's `parked_until`, through the
//! plane's report and its commit, to the fleet's thread, capped there at one
//! idle window from the database's clock.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_runner::timing::{RUN_TTL, SANDBOX_PARK_IDLE};
use std::borrow::Cow;

use af_core::id::Uuid7;

use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use jiff::Timestamp;

use super::thread;
use crate::report_commit::{RESPONSE_ACCEPTED, RESUME_TURN_ID};
use crate::report_seed::{Held, SLICE, SLICE_MS, held};
use crate::seed::seeded_parts;
use crate::support::Fixtures;

/// A processed report on `held`'s run, asking to park its sandbox until
/// `parked_until`.
pub(crate) fn processed(held: &Held, parked_until: Option<Timestamp>) -> ReportRequest<'_> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: None,
        run_id: Cow::Borrowed(held.issued.run_id.as_str()),
        turn_id: Cow::Borrowed(held.turn_id.as_str()),
        fencing_token: held.fence.as_u64(),
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed(RESPONSE_ACCEPTED),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: SLICE_MS.unsigned_abs(),
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(RESUME_TURN_ID),
        },
        tool_calls: None,
        parked_until,
        memory: Vec::new(),
        share_overlay: None,
    }
}

/// Runs `write`, answering its output and the window a park it stores may
/// last: one idle window past the database clock before it, to one past the
/// clock after it.
async fn window_around<T>(
    fixtures: &Fixtures,
    write: impl Future<Output = T>,
) -> (T, std::ops::RangeInclusive<Timestamp>) {
    let (output, clock) = fixtures.clock_around(write).await;
    let idle = |at: &Timestamp| af_core::clock::after(*at, SANDBOX_PARK_IDLE);
    (output, idle(clock.start())..=idle(clock.end()))
}

/// `runner` is assigned `fleet` and releases it asking to park its sandbox until
/// `asked`; answers the park the thread then stores.
async fn released(
    fixtures: &Fixtures,
    fleet: &Uuid7,
    runner: &Uuid7,
    asked: Option<Timestamp>,
) -> Option<Timestamp> {
    let runs = fixtures.runs();
    let assigned = runs
        .assign(fleet, runner, RUN_TTL)
        .await
        .expect("the assignment answers")
        .expect("the runner wins its own fleet");
    let mut connection = fixtures.database.acquire().await.expect("a connection");
    runs.release_through(&mut connection, fleet, assigned.fence, asked)
        .await
        .expect("the release lands");
    drop(connection);
    thread(fixtures, fleet).await.0
}

/// A report that left its sandbox parked records the park on the fleet's thread,
/// in the report's own transaction, cut to one idle window from the commit.
#[tokio::test]
async fn test_a_report_carrying_parked_until_records_the_park() {
    let held = held().await;
    let reported_at = af_core::clock::after(held.now, SLICE);
    let asked = af_core::clock::after(reported_at, SANDBOX_PARK_IDLE.saturating_mul(3));
    let plane = held.fixtures.plane();
    let request = processed(&held, Some(asked));

    let (reported, window) = Box::pin(window_around(
        &held.fixtures,
        plane.report_with(
            &held.runner,
            &request,
            reported_at,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        ),
    ))
    .await;
    let reported = reported.expect("the plane settles the report");

    let (stored, keeper) = thread(&held.fixtures, &held.fleet).await;
    let stored = stored.expect("the report recorded a park");
    assert!(
        window.contains(&stored),
        "the thread parks the fleet one idle window and no longer: {stored} outside {window:?}"
    );
    assert_eq!(keeper, Some(held.runner.clone()));
    let receipt = reported
        .park
        .expect("the native response names the accepted park");
    assert_eq!(receipt.expires_at, stored);
    assert_eq!(receipt.run_id, held.issued.run_id.as_str());
    assert_eq!(receipt.fencing_token, held.fence.as_u64());
    let repeated = plane
        .report_with(
            &held.runner,
            &request,
            reported_at,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("replay reads the park");
    assert!(repeated.repeated);
    assert_eq!(repeated.park, Some(receipt));
    held.fixtures.cleanup().await;
}

/// Drop a committed response, let the next turn consume its park, then
/// redeliver the exact request. The old report may neither charge again nor
/// attach the consumed park to the new assignment.
#[tokio::test]
async fn replay_after_a_fresh_issue_settles_once_without_recreating_the_park() {
    use crate::{queue, seed};

    let held = held().await;
    let plane = held.fixtures.plane();
    super::live(&held.fixtures, &held.runner).await;
    let at = af_core::clock::after(held.now, SLICE);
    let request = processed(&held, Some(af_core::clock::after(at, SANDBOX_PARK_IDLE)));
    let deliver = async || {
        plane
            .report_with(
                &held.runner,
                &request,
                at,
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await
            .expect("deliver the same report")
    };
    let first = deliver().await;
    assert!(!first.repeated && first.park.is_some());
    let charged = held.fixtures.ledger_rows(&held.turn_id).await;
    assert!(charged > 0);
    let next = queue::enqueue(
        &held.fixtures.database,
        &held.fleet,
        &held.acquired.workspace_id,
        seed::ACTOR,
        seed::EVENT_TYPE,
        seed::REQUEST_JSON,
        held.now,
    )
    .await;
    let fresh = seed::select_fleet(&held.runs, &held.runner, &held.fleet)
        .await
        .expect("the keeper claims the new turn");
    assert_eq!(fresh.turn_id, next);
    assert!(fresh.resume_park);
    crate::report_seed::issue_received(&held.runs, &held.runner, &fresh, &held.tenant, held.now)
        .await;
    assert!(thread(&held.fixtures, &held.fleet).await.0.is_none());
    let replay = deliver().await;
    assert!(replay.repeated && replay.park.is_none());
    assert_eq!(held.fixtures.ledger_rows(&held.turn_id).await, charged);
    assert!(!held.fixtures.turn_settled(&next).await);
    assert!(thread(&held.fixtures, &held.fleet).await.0.is_none());
    held.fixtures.cleanup().await;
}

/// What the release stores for each park a runner may ask: an ask inside the
/// window is kept as asked, one past it is cut to the window's end, and one
/// already behind the database clock, or none at all, parks nothing.
#[tokio::test]
async fn test_the_stored_park_is_capped_at_one_idle_window() {
    let fixtures = Fixtures::create().await;
    let (fleet, _workspace, _tenant, [runner]) = seeded_parts::<1>(&fixtures).await;

    let inside = af_core::clock::after(fixtures.database_now().await, SANDBOX_PARK_IDLE / 2);
    assert_eq!(
        released(&fixtures, &fleet, &runner, Some(inside)).await,
        Some(inside),
        "an ask inside the window is kept as asked"
    );
    for asked in [
        af_core::clock::after(inside, SANDBOX_PARK_IDLE),
        Timestamp::MAX,
    ] {
        let (stored, window) =
            window_around(&fixtures, released(&fixtures, &fleet, &runner, Some(asked))).await;
        let stored = stored.expect("a far ask still parks");
        assert!(
            window.contains(&stored),
            "asked {asked}, stored {stored}: past one idle window"
        );
    }
    let behind = af_core::clock::before(fixtures.database_now().await, SLICE);
    assert_eq!(
        released(&fixtures, &fleet, &runner, Some(behind)).await,
        None,
        "an ask already behind the clock parks nothing"
    );
    assert_eq!(
        released(&fixtures, &fleet, &runner, None).await,
        None,
        "no ask parks nothing"
    );
    fixtures.cleanup().await;
}

/// Expiry may free the worker before a late report settles completion/usage.
/// The report must not turn that already-reusable worker into a future park.
#[tokio::test]
async fn test_expired_late_report_settles_without_a_new_park() {
    let held = held().await;
    held.fixtures
        .age(
            crate::rows::Row::Run(&held.issued.run_id),
            "run_expires_at",
            RUN_TTL.saturating_mul(2),
        )
        .await;
    held.fixtures
        .age(
            crate::rows::Row::Thread(&held.fleet),
            "run_expires_at",
            RUN_TTL.saturating_mul(2),
        )
        .await;
    let request = processed(
        &held,
        Some(af_core::clock::after(held.now, SANDBOX_PARK_IDLE)),
    );
    let result = held
        .fixtures
        .plane()
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("late completion still settles");
    assert!(!result.repeated);
    assert!(result.park.is_none());
    assert!(thread(&held.fixtures, &held.fleet).await.0.is_none());
    held.fixtures.cleanup().await;
}
