//! Heartbeat recovery and stale-state reconciliation.

#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::borrow::Cow;

use af_core::error_code::INTERNAL_DB_QUERY;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_wire::runner::{HeartbeatRequest, NetworkPolicy, ParkedFleets, SandboxTier};
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_runner::heartbeat::parked::prove;
use afd_runner::reconcile::REASON_NO_CAPABILITY_REPORT;
use afd_runner::{Beat, NO_REPORT};
use jiff::Timestamp;

use super::Verdict;
use super::requests::{ONE_BEAT, capable, enrolment};
use super::support::Fixtures;
use crate::rows::Row;

/// What a park reconcile that did not land is logged under.
const PARKS_RECONCILE_FAILED: &str = "runner_parks_reconcile_failed";

/// Moves the table the release read joins out of its way, in a database of
/// the test's own; the beat's other statements never read it.
const MOVE_FLEETS: &str = "ALTER TABLE fleet.fleets RENAME TO fleets_moved";

/// `runner` beats once at `now`, listing `fleet` as parked.
async fn beats_parking(fixtures: &Fixtures, runner: &Uuid7, fleet: &str, now: Timestamp) -> Beat {
    let request = HeartbeatRequest {
        parked: ParkedFleets(vec![Cow::Borrowed(fleet)]),
        ..NO_REPORT
    };
    let parked = prove(request.parked.clone());
    fixtures
        .runners()
        .heartbeat(runner, &request, parked.as_ref(), now)
        .await
        .expect("a release read that fails does not fail the beat")
}

/// A host whose stored report no longer reads as one has proved nothing: the
/// next beat that carries no report degrades the row, and names why.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_a_stored_report_that_no_longer_reads_degrades_the_row_on_the_next_beat() {
    let fixtures = Fixtures::create().await;
    let enrolled = fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("enrolment must succeed");
    let runner = enrolled.runner_id.clone();
    let reported = fixtures
        .runners()
        .heartbeat(
            &runner,
            &HeartbeatRequest {
                capability_report: Some(capable()),
                ..NO_REPORT
            },
            None,
            fixtures.after(ONE_BEAT),
        )
        .await
        .expect("the first report lands");
    assert_eq!(reported.verdict, Verdict::Healthy, "a reported host");
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query("UPDATE runner.runners SET capability_report = '{}'::jsonb WHERE id = $1")
        .bind(&runner)
        .execute(&mut *connection)
        .await
        .expect("the unreadable report fixture lands");
    drop(connection);

    let answered = fixtures
        .runners()
        .heartbeat(&runner, &NO_REPORT, None, fixtures.after(ONE_BEAT * 2))
        .await
        .expect("a beat over an unreadable report still answers");

    assert_eq!(
        answered.verdict,
        Verdict::Degraded {
            reason: REASON_NO_CAPABILITY_REPORT
        }
    );
    assert_eq!(
        fixtures.text(Row::Runner(&runner), "degraded_reason").await,
        Some("no capability report".to_owned()),
        "the reason is on the row an operator inspects"
    );
    fixtures.cleanup().await;
}

/// A stored report repairs a stale verdict without needing a fresh report.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_a_stored_report_repairs_a_stale_verdict() {
    let fixtures = Fixtures::create().await;
    let enrolled = fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("enrolment must succeed");
    let report = serde_json::to_string(&capable()).expect("the report shape serializes");
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query(
        "UPDATE runner.runners SET capability_report = $2::jsonb, \
         degraded_reason = 'stale fixture' WHERE id = $1",
    )
    .bind(&enrolled.runner_id)
    .bind(report)
    .execute(&mut *connection)
    .await
    .expect("the stale verdict fixture lands");
    drop(connection);

    let answered = fixtures
        .runners()
        .heartbeat(
            &enrolled.runner_id,
            &NO_REPORT,
            None,
            fixtures.after(ONE_BEAT),
        )
        .await
        .expect("the stored report remains usable");

    assert_eq!(answered.verdict, Verdict::Healthy);
    assert_eq!(
        fixtures
            .text(Row::Runner(&enrolled.runner_id), "degraded_reason")
            .await,
        None,
        "a healthy verdict clears the reason"
    );
    fixtures.cleanup().await;
}

/// A token that authenticated against a row since reaped fails closed.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_a_vanished_runner_is_its_own_failure() {
    let fixtures = Fixtures::create().await;
    let enrolled = fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("enrolment must succeed");
    let phantom = Uuid7::parse("019329c5-0000-7000-8000-0000000000ff")
        .expect("the fixture identifier is canonical");

    let read = fixtures.runners().self_record(&phantom).await;
    let beat = fixtures
        .runners()
        .heartbeat(&phantom, &NO_REPORT, None, fixtures.enrolled_at())
        .await;

    for outcome in [read.err(), beat.err()] {
        let error = outcome.expect("a phantom runner must not resolve");
        assert!(error.is_runner_vanished());
        assert_eq!(error.code().as_str(), "UZ-RUN-001");
        assert_eq!(error.detail(), "runner not found");
    }
    fixtures
        .runners()
        .self_record(&enrolled.runner_id)
        .await
        .expect("a phantom's failure must not disturb a real row");
    fixtures.cleanup().await;
}

/// A release read that fails answers no release, and says why: the runner
/// keeps its parks one beat longer while the beat itself lands. The same
/// listed fleet, which no thread of this runner's holds, is answered back for
/// release while the read works, so the empty answer is the failure's.
#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_a_release_read_that_fails_releases_nothing_and_warns() {
    let fixtures = Fixtures::create_isolated().await;
    let enrolled = fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("enrolment must succeed");
    let runner = &enrolled.runner_id;
    let fleet = mint_id();
    let working = beats_parking(&fixtures, runner, fleet.as_str(), fixtures.after(ONE_BEAT)).await;
    // Renaming a table is the owner's right; the beat under test keeps the
    // api pool.
    move_fleets(&fixtures).await;

    let log = Capture::install();
    let failed = beats_parking(
        &fixtures,
        runner,
        fleet.as_str(),
        fixtures.after(ONE_BEAT * 2),
    )
    .await;
    let warned = log.only(PARKS_RECONCILE_FAILED).fields;
    drop(log);

    assert_eq!(working.release_parked, [fleet], "the read works first");
    assert!(
        failed.release_parked.is_empty(),
        "{:?}",
        failed.release_parked
    );
    assert_eq!(
        warned.get("error_code").map(String::as_str),
        Some(INTERNAL_DB_QUERY.as_str())
    );
    assert_eq!(
        warned.get("runner_id").map(String::as_str),
        Some(runner.as_str())
    );
    fixtures.cleanup().await;
}

async fn move_fleets(fixtures: &Fixtures) {
    let owner = fixtures.open(DbRole::Migrator).await;
    let mut connection = owner.acquire().await.expect("an owner connection");
    sqlx::query(MOVE_FLEETS)
        .execute(&mut *connection)
        .await
        .expect("the private database's table moves");
    drop(connection);
    owner.close().await;
}
