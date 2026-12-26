//! A refused report frees the lane its run still holds.
//!
//! A report the daemon refuses writes nothing, so the run stays `active`. The
//! runner has already dropped it, and the reaper judges only connectionless
//! and closed-connection attempts, so a run on a live connection held its lane
//! until the connection ended and every message behind it waited. Only the
//! lane's own live holder is freed; a holder that was superseded has nothing
//! the lane still depends on.
//!
//! Named `test_integration_*` so `make test-unit` compiles and lints these without
//! needing datastores, and `make test-integration` is the only lane that
//! executes them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_core::turn::status::PROCESSED;
use afd_db::config::DbRole;
use afd_fleet::run::Committed;

use crate::report_commit::{RESPONSE_ACCEPTED, report};
use crate::report_seed::{Held, held, held_in, hold_another};
use crate::rows::{LAPSE, Row};
use crate::support::Fixtures;

/// The status the reaper leaves a run it ended.
const EXPIRED: &str = "expired";

/// Refuses the one write that dates a run's expiry in the past, which is how a
/// refusal hands its run to the reaper, so freeing the lane fails while every
/// other write to a run still lands.
const FAIL_DETACH: &str = "CREATE FUNCTION fleet.refuse_run_detach() RETURNS trigger \
    LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected detach failure'; END $$; \
    CREATE TRIGGER refuse_run_detach BEFORE UPDATE ON loops.runs \
    FOR EACH ROW WHEN (NEW.run_expires_at < now()) \
    EXECUTE FUNCTION fleet.refuse_run_detach()";

/// Moves `turn` out of `loops.active_turns` into `loops.done_turns` under a
/// status the report's guard does not accept, as a write that settled the turn
/// ahead of its own run's report leaves it.
async fn settle_ahead_of_report(held: &Held, turn: &Uuid7) {
    let mut connection = held
        .fixtures
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    let moved = sqlx::query(
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *) \
         INSERT INTO loops.done_turns \
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            answer_text, resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, \
            interpreted_at, settled_at, durable_task_id, durable_task_generation, \
            durable_task_activity, durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, $2, \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, 'settled ahead', resumes_turn_id, run_fence, input_run_id, \
                input_fence, now(), NULL, now(), durable_task_id, durable_task_generation, \
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL), \
                created_at FROM moved",
    )
    .bind(turn)
    .bind(PROCESSED)
    .execute(&mut *connection)
    .await
    .expect("the turn archives under a status the guard refuses");
    assert_eq!(moved.rows_affected(), 1);
}

// Value: protects=a message sent behind a run whose report was refused is not
// held for as long as that runner's connection lives; fails_when=the refusal
// leaves the run active, or frees a lane the run no longer holds; why_new=the
// reaper never judges a run on a live connection, so a refusal had no way out;
// seam=commit_report over live Postgres, the report's own turn already settled.
#[tokio::test]
async fn test_a_refused_report_frees_the_lane_its_run_holds() {
    let held = held().await;
    let run_id = &held.issued.run_id;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");
    settle_ahead_of_report(&held, &held.turn_id).await;
    assert_eq!(
        held.fixtures
            .text(Row::Thread(&held.fleet), "active_run_id")
            .await,
        Some(run_id.to_string()),
        "the run must hold the lane going in, or this test proves nothing"
    );

    let refused = runs
        .commit_report(report(
            run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            held.now,
        ))
        .await
        .expect("a refused report is an answer, not a fault");

    assert!(matches!(refused, Committed::Fenced { .. }));
    assert_eq!(
        held.fixtures
            .text(Row::Thread(&held.fleet), "active_run_id")
            .await,
        None,
        "the refused run must not keep the lane"
    );
    assert_eq!(
        held.fixtures.text(Row::Run(run_id), "status").await,
        Some(EXPIRED.to_owned()),
        "the refused run ends, so the reaper's bill and the lane's release agree"
    );

    held.fixtures.cleanup().await;
}

// Value: protects=the lane a later assignment took is left as the refusal found it
// when the displaced holder's late report is refused; fails_when=a refusal frees
// by lane instead of by the run's own fence; why_new=the refusal now acts on the
// lane, so the superseded case needed its own guard; seam=commit_report over
// live Postgres, a lapsed holder reassigned before its report arrives.
#[tokio::test]
async fn test_a_superseded_report_leaves_the_lane_as_it_found_it() {
    let held = held().await;
    let run_id = &held.issued.run_id;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");
    held.fixtures
        .age(Row::Thread(&held.fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = crate::seed::select_fleet(&held.runs, &held.spare, &held.fleet)
        .await
        .expect("a lapsed assignment is winnable");
    assert!(reassigned.fence > held.fence);
    let lane = |column: &'static str| held.fixtures.text(Row::Thread(&held.fleet), column);
    let before = (
        lane("fencing_token").await,
        lane("status").await,
        lane("active_run_id").await,
        lane("run_expires_at").await,
    );

    let refused = runs
        .commit_report(report(
            run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            held.now,
        ))
        .await
        .expect("a fenced report is an answer, not a fault");

    assert!(matches!(refused, Committed::Fenced { .. }));
    let after = (
        lane("fencing_token").await,
        lane("status").await,
        lane("active_run_id").await,
        lane("run_expires_at").await,
    );
    assert_eq!(
        before, after,
        "the displaced holder's refusal must not touch the lane its successor took"
    );

    held.fixtures.cleanup().await;
}

// Value: protects=the runner is still told its report was refused when the
// refusal's own lane release fails; fails_when=a failed release replaces the
// refusal with a fault, or leaves the run half-detached; why_new=the release
// is best effort and its failure arm had no case; seam=commit_report over live
// Postgres, the detach write refused by an injected trigger.
#[tokio::test]
async fn test_a_failed_lane_release_still_answers_the_refusal_and_leaves_the_run() {
    let held = held_in(Fixtures::create_isolated().await).await;
    let run_id = &held.issued.run_id;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");
    settle_ahead_of_report(&held, &held.turn_id).await;
    let owner = held.fixtures.open(DbRole::Migrator).await;
    sqlx::raw_sql(FAIL_DETACH)
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("the detach fault installs");

    let refused = runs
        .commit_report(report(
            run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            held.now,
        ))
        .await
        .expect("a failed release must not turn the refusal into a fault");

    assert!(matches!(refused, Committed::Fenced { .. }));
    assert_eq!(
        held.fixtures
            .text(Row::Thread(&held.fleet), "active_run_id")
            .await,
        Some(run_id.to_string()),
        "a release that failed leaves the run holding the lane, as before"
    );
    assert_eq!(
        held.fixtures.text(Row::Run(run_id), "status").await,
        Some(afd_state::sql::RUN_STATUS_ACTIVE.to_owned()),
        "a release that failed ends nothing"
    );
    owner.close().await;
    held.fixtures.cleanup().await;
}

// Value: protects=a refusal frees its own run's lane and no other fleet's; fails_when=the
// release sweeps every overdue attempt instead of the refused run, so a fleet
// whose holder merely lapsed is expired by a report that was never its own;
// why_new=the release reuses the reaper, whose batch spans the whole
// database; seam=commit_report over live Postgres, a neighbour's overdue run beside it.
#[tokio::test]
async fn test_a_refused_report_frees_only_its_own_run() {
    let held = held_in(Fixtures::create_isolated().await).await;
    let run_id = &held.issued.run_id;
    let (neighbour_run, neighbour_fleet) = hold_another(&held).await;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");
    settle_ahead_of_report(&held, &held.turn_id).await;
    held.fixtures
        .lapse_holder(&neighbour_run, &neighbour_fleet)
        .await;

    let refused = runs
        .commit_report(report(
            run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            held.now,
        ))
        .await
        .expect("a refused report is an answer, not a fault");

    assert!(matches!(refused, Committed::Fenced { .. }));
    assert_eq!(
        held.fixtures.text(Row::Run(run_id), "status").await,
        Some(EXPIRED.to_owned()),
        "the refused run ends"
    );
    assert_eq!(
        held.fixtures.text(Row::Run(&neighbour_run), "status").await,
        Some(afd_state::sql::RUN_STATUS_ACTIVE.to_owned()),
        "a neighbour's overdue run is not this report's to end"
    );
    assert_eq!(
        held.fixtures
            .text(Row::Thread(&neighbour_fleet), "active_run_id")
            .await,
        Some(neighbour_run.to_string()),
        "the neighbour's lane is still held by its own run"
    );
    held.fixtures.cleanup().await;
}
