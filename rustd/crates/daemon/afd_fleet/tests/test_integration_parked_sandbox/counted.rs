//! Who won an assignment on a parked fleet, as the parked-assignments counter records it.
//! The keeper's assignment counts only when its event resumes the park, so it is
//! read through the run the assignment hands out.
//!
//! The counter is process-wide and the suite's tests run in parallel, so a
//! assignment here is read as a movement of its own series rather than an exact
//! total: other parked-sandbox tests assign parked fleets at the same time.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::{clock, id::Uuid7};
use afd_runner::capacity::authority::Decision;
use afd_runner::timing::{RUN_TTL, RUNNER_OFFLINE_AFTER, SANDBOX_PARK_IDLE};

use af_observability::test_util::Capture;
use afd_fleet::run::{Acquired, Billed, Kind, Runs};
use jiff::Timestamp;

use super::{beat, beats_at, live, park, thread};
use crate::rows::{LAPSE, Row};
use crate::seed::{self, MODEL, POSTURE, PROVIDER, Seeded, seeded, seeded_parts};
use crate::support::Fixtures;

/// The family a won assignment on a parked fleet counts under.
const PARKED_ASSIGNMENTS: &str = "agentsfleet_run_parked_assignments_total";

/// Its one label, and the two outcomes it names.
const OUTCOME: &str = "outcome";
const KEEPER: &str = "keeper";
const OTHER_AFTER_LAPSE: &str = "other_after_lapse";

/// Assignments one test makes in a row. Well past every parked assignment a neighbour in
/// this suite makes, so a counter moved by neighbours cannot pass for them.
const ASSIGNMENTS_IN_A_ROW: u64 = 16;

/// When a park made here lapses: after every assignment one test makes in a row.
fn until(fixtures: &Fixtures) -> Timestamp {
    fixtures.after(SANDBOX_PARK_IDLE)
}

/// The series `outcome` names, read now.
fn assignments(capture: &Capture, outcome: &str) -> u64 {
    capture.sum(PARKED_ASSIGNMENTS, &[(OUTCOME, outcome)])
}

/// `runner` wins `fleet`'s thread.
async fn wins(runs: &Runs, fleet: &Uuid7, runner: &Uuid7) {
    runs.assign(fleet, runner, RUN_TTL)
        .await
        .expect("the assignment answers")
        .expect("the thread is won");
}

/// A fleet holding an event, whose one runner is live and parks its sandbox.
async fn parked(fixtures: &Fixtures) -> Seeded<1> {
    let seeded = seeded::<1>(fixtures).await;
    let [keeper] = &seeded.runners;
    live(fixtures, keeper).await;
    park(
        &fixtures.runs(),
        fixtures,
        &seeded.fleet,
        keeper,
        until(fixtures),
    )
    .await;
    seeded
}

/// The keeper runs its parked fleet at `now`, and the run row is written,
/// so the run left to lapse is one the next assignment reassigns.
async fn runs_at(runs: &Runs, seeded: &Seeded<1>, now: Timestamp) -> Acquired {
    let [keeper] = &seeded.runners;
    let acquired = seed::select_fleet(runs, keeper, &seeded.fleet)
        .await
        .expect("the keeper runs its parked fleet");
    let billed = Billed {
        tenant_id: &seeded.tenant,
        posture: POSTURE,
        provider: PROVIDER,
        model: MODEL,
    };
    runs.issue(keeper, &acquired, billed, now)
        .await
        .expect("the run row is written")
        .expect("the assignment is still held");
    acquired
}

/// Issuance clears the database park before the worker takes the sandbox.
/// A beat during that handoff must preserve it on the assigned runner alone.
#[tokio::test]
async fn a_beat_preserves_the_park_during_transfer_to_its_next_run() {
    let fixtures = Fixtures::create().await;
    let seeded = parked(&fixtures).await;
    let [keeper] = &seeded.runners;
    let (other_fleet, _, _, [other]) = seeded_parts::<1>(&fixtures).await;
    live(&fixtures, &other).await;
    let now = fixtures.enrolled_at();
    let fresh = runs_at(&fixtures.runs(), &seeded, now).await;
    assert!(fresh.resume_park);
    assert!(thread(&fixtures, &seeded.fleet).await.0.is_none());

    let listed = [seeded.fleet.as_str(), other_fleet.as_str()];
    let reply = beats_at(&fixtures, keeper, &beat(&listed), now).await;
    assert_eq!(reply.release_parked, [other_fleet.as_str()]);
    let elsewhere = beats_at(&fixtures, &other, &beat(&[seeded.fleet.as_str()]), now).await;
    assert_eq!(elsewhere.release_parked, [seeded.fleet.as_str()]);
    fixtures.cleanup().await;
}

/// A handoff requires the current active run, fence and unexpired lease.
#[tokio::test]
async fn a_beat_releases_an_expired_or_superseded_handoff() {
    for (change, status) in [
        (
            "UPDATE loops.runs SET run_expires_at = statement_timestamp() WHERE thread_id = $1",
            None,
        ),
        (
            "UPDATE loops.threads SET fencing_token = fencing_token + 1 WHERE id = $1",
            None,
        ),
        (
            "UPDATE loops.threads SET active_run_id = NULL WHERE id = $1",
            None,
        ),
        (
            "UPDATE loops.runs SET status = $2 WHERE thread_id = $1",
            Some(afd_state::sql::RUN_STATUS_EXPIRED),
        ),
    ] {
        let fixtures = Fixtures::create_isolated().await;
        let seeded = parked(&fixtures).await;
        let [keeper] = &seeded.runners;
        let now = fixtures.enrolled_at();
        let fresh = runs_at(&fixtures.runs(), &seeded, now).await;
        assert!(fresh.resume_park);
        let mut update = sqlx::query(change).bind(&seeded.fleet);
        if let Some(status) = status {
            update = update.bind(status);
        }
        let changed = update
            .execute(
                &mut *fixtures
                    .database
                    .acquire()
                    .await
                    .expect("a fixture connection"),
            )
            .await
            .expect("expire the handoff");
        assert_eq!(changed.rows_affected(), 1);
        let reply = beats_at(&fixtures, keeper, &beat(&[seeded.fleet.as_str()]), now).await;
        assert_eq!(reply.release_parked, [seeded.fleet.as_str()]);
        fixtures.cleanup().await;
    }
}

async fn age_connected_run(fixtures: &Fixtures, fleet: &Uuid7) {
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("fixture connection");
    let aged = sqlx::query(
        "UPDATE loops.runs SET run_expires_at = statement_timestamp() WHERE thread_id = $1",
    )
    .bind(fleet)
    .execute(&mut *connection)
    .await
    .expect("age connected run");
    assert_eq!(aged.rows_affected(), 1);
}

/// The stream's own deadline controls a connected handoff.
#[tokio::test]
async fn a_connected_handoff_ends_on_close_or_heartbeat_expiry() {
    for change in [
        "UPDATE runner.connections SET closed_at = statement_timestamp() WHERE id = $1",
        "UPDATE runner.connections SET heartbeat_expires_at = statement_timestamp() WHERE id = $1",
    ] {
        // A global host sweep would otherwise reap this deliberately expired
        // connection and count our active run alongside its own attempts.
        let fixtures = Fixtures::create_isolated().await;
        let seeded = parked(&fixtures).await;
        let [keeper] = &seeded.runners;
        let runners = fixtures.runners();
        let token = runners
            .platform()
            .rotate_token(keeper, "park-handoff", clock::now())
            .await
            .expect("rotate the test runner token");
        let Decision::Allowed(owner) = runners
            .acquire_connection(keeper, token.digest().clone(), None, clock::now())
            .await
            .expect("connect the runner")
        else {
            unreachable!("the new token acquires a connection");
        };
        let connection = owner.connection().clone();
        let runs = fixtures.runs().for_connection(owner);
        let now = fixtures.enrolled_at();
        let fresh = runs_at(&runs, &seeded, now).await;
        assert!(fresh.resume_park);
        // Only the connection renews after issue. An elapsed run deadline
        // must not end a connected handoff while the connection stays live.
        age_connected_run(&fixtures, &seeded.fleet).await;
        let listed = [seeded.fleet.as_str()];
        let held = beats_at(&fixtures, keeper, &beat(&listed), now).await;
        assert!(held.release_parked.is_empty(), "{held:?}");
        let changed = sqlx::query(change)
            .bind(&connection)
            .execute(
                &mut *fixtures
                    .database
                    .acquire()
                    .await
                    .expect("a fixture connection"),
            )
            .await
            .expect("end connection authority");
        assert_eq!(changed.rows_affected(), 1);
        let released = beats_at(&fixtures, keeper, &beat(&listed), now).await;
        assert_eq!(released.release_parked, listed);
        fixtures.cleanup().await;
    }
}

/// The keeper's fresh event resumes its live park, and counts as the
/// keeper's assignment.
#[tokio::test]
async fn test_the_keepers_assignment_counts_as_the_keepers() {
    let capture = Capture::install();
    let fixtures = Fixtures::create().await;
    let seeded = parked(&fixtures).await;
    let before = assignments(&capture, KEEPER);

    let fresh = runs_at(&fixtures.runs(), &seeded, fixtures.enrolled_at()).await;

    let after = assignments(&capture, KEEPER);
    assert!(fresh.resume_park, "the fresh event resumes the park");
    assert!(after > before, "{before} -> {after}");
    fixtures.cleanup().await;
}

/// The keeper's reassignments on its live park count nothing: each starts its
/// event clean, since the first attempt may have run in the parked sandbox.
/// Bounded for the module note's reason: the reassignments move the keeper
/// series by fewer than their own number.
#[tokio::test]
async fn test_the_keepers_reassignments_on_a_live_park_count_nothing() {
    let capture = Capture::install();
    let fixtures = Fixtures::create().await;
    let seeded = parked(&fixtures).await;
    let runs = fixtures.runs();
    let first = runs_at(&runs, &seeded, fixtures.enrolled_at()).await;
    assert_eq!(first.kind, Kind::Fresh);
    let before = assignments(&capture, KEEPER);

    for _reassignment in 0..ASSIGNMENTS_IN_A_ROW {
        // The keeper's run outlives its thread: the next assignment reassigns it.
        fixtures
            .age(Row::Thread(&seeded.fleet), "run_expires_at", LAPSE)
            .await;
        let run = runs_at(&runs, &seeded, fixtures.enrolled_at()).await;
        assert_eq!(run.kind, Kind::Reassigned);
        assert!(!run.resume_park, "a reassignment builds fresh");
    }

    let moved = assignments(&capture, KEEPER) - before;
    assert!(
        moved < ASSIGNMENTS_IN_A_ROW,
        "{ASSIGNMENTS_IN_A_ROW} reassignments on a live park moved the keeper series by {moved}"
    );
    fixtures.cleanup().await;
}

/// The lapse is the keeper's: it fell silent while its park stood. A park
/// past its own deadline is no park, and an assignment over it counts nothing.
#[tokio::test]
async fn test_another_runners_assignment_after_a_lapse_counts_as_other_after_lapse() {
    let capture = Capture::install();
    let fixtures = Fixtures::create().await;
    let (fleet, _workspace, _tenant, [keeper, other]) = seeded_parts::<2>(&fixtures).await;
    let runs = fixtures.runs();
    live(&fixtures, &keeper).await;
    park(&runs, &fixtures, &fleet, &keeper, until(&fixtures)).await;
    let before = assignments(&capture, OTHER_AFTER_LAPSE);

    let silence = RUNNER_OFFLINE_AFTER.saturating_mul(2);
    fixtures
        .age(Row::Runner(&keeper), "last_seen_at", silence)
        .await;
    wins(&runs, &fleet, &other).await;

    let after = assignments(&capture, OTHER_AFTER_LAPSE);
    assert!(after > before, "{before} -> {after}");
    fixtures.cleanup().await;
}

/// Assignments on a fleet nobody parks count under neither outcome. Bounded
/// rather than exact, for the reason the module note gives: the assignments made
/// here move the counter by fewer than their own number.
#[tokio::test]
async fn test_assignments_on_an_unparked_fleet_count_nothing() {
    let capture = Capture::install();
    let fixtures = Fixtures::create().await;
    let (fleet, _workspace, _tenant, runners) = seeded_parts::<2>(&fixtures).await;
    let runs = fixtures.runs();
    let before = (
        assignments(&capture, KEEPER),
        assignments(&capture, OTHER_AFTER_LAPSE),
    );

    let rounds = usize::try_from(ASSIGNMENTS_IN_A_ROW).expect("sixteen fits a usize");
    for runner in runners.iter().cycle().take(rounds) {
        let assigned = runs
            .assign(&fleet, runner, RUN_TTL)
            .await
            .expect("the assignment answers")
            .expect("a free thread is won");
        runs.release(&fleet, assigned.fence)
            .await
            .expect("an empty assignment lets go");
    }

    let moved = (
        assignments(&capture, KEEPER) - before.0,
        assignments(&capture, OTHER_AFTER_LAPSE) - before.1,
    );
    assert!(
        moved.0 < ASSIGNMENTS_IN_A_ROW && moved.1 < ASSIGNMENTS_IN_A_ROW,
        "{ASSIGNMENTS_IN_A_ROW} unparked assignments moved the parked-assignments counter by {moved:?}"
    );
    fixtures.cleanup().await;
}
