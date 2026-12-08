//! An empty assignment commits none of the four.
//!
//! The fence is what a transaction could silently
//! break: wrap four writes around an assignment and it is easy to end up committing
//! the three that carry no guard of their own. Both cases here drive an assignment
//! that matches no row and assert the same emptiness; what differs is WHY the
//! assignment missed, which is the distinction the disposition read exists to make
//! and the reason neither is answered the way a settled run is.
//!
//! Named `integration_*` so `make test-unit` compiles and lints these without
//! needing datastores, and `make test-integration` is the only lane that
//! executes them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_fleet::run::Committed;

use crate::report_commit::{RESPONSE_ACCEPTED, report};
use crate::report_seed::held;
use crate::rows::{LAPSE, Row};

/// A superseded report commits nothing, by either route.
#[tokio::test]
async fn test_a_superseded_report_commits_nothing() {
    let held = held().await;
    let run_id = &held.issued.run_id;
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");

    // The holder dies and its work is taken back, which bumps the fleet's
    // fencing sequence past the token the first run carries.
    held.fixtures
        .age(Row::Thread(&held.fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = crate::seed::select_fleet(&held.runs, &held.spare, &held.fleet)
        .await
        .expect("a lapsed assignment is winnable");
    assert!(
        reassigned.fence > held.fence,
        "the reassignment must outrank the holder it displaced, or this test proves nothing"
    );

    // Reassignment bills the lapsed run's tail runtime once; flush the async
    // settlement queue before snapshotting the balance so a concurrent suite's
    // settler cannot drain this charge mid-test. The stale report itself must
    // write zero additional balance debit, usage line, or settlement.
    let mut conn = held.fixtures.database.acquire().await.expect("settler");
    sqlx::query("SELECT billing.settle_usage_events(1000, $1, $2)")
        .bind(af_wire::usage::LineKind::Model.as_str())
        .bind(af_wire::usage::LineKind::Runtime.as_str())
        .execute(&mut *conn)
        .await
        .expect("settle reassignment runtime line");
    drop(conn);
    let balance_after_reassign = held.fixtures.balance(&held.tenant).await;
    let lines_after_reassign = held.fixtures.ledger_rows(&held.turn_id).await;

    let fenced = runs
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
    assert!(
        matches!(fenced, Committed::Fenced { .. }),
        "the displaced holder must not win the report; the current holder's result wins"
    );
    assert!(!held.fixtures.turn_settled(&held.turn_id).await);
    assert_eq!(
        held.fixtures.balance(&held.tenant).await,
        balance_after_reassign,
        "a superseded report must not debit the wallet"
    );
    assert_eq!(
        held.fixtures.ledger_rows(&held.turn_id).await,
        lines_after_reassign,
        "a superseded report must not insert additional usage lines"
    );
    assert_eq!(
        held.fixtures
            .text(Row::Event(&held.fleet, &held.turn_id), "status")
            .await,
        Some(af_core::turn::status::RECEIVED.to_owned())
    );

    // The same empty assignment for a different reason: the row was deleted
    // while this very late report was in flight. There is nothing left
    // to report against and nothing stored to hand back, so it is refused like
    // a lost fence rather than acknowledged like a settled run.
    held.fixtures.delete_run(run_id).await;
    let vanished = runs
        .commit_report(report(
            run_id,
            &held.runner,
            &run,
            (&held.run_key, &held.pricing),
            RESPONSE_ACCEPTED,
            held.now,
        ))
        .await
        .expect("a report against a row that is gone is an answer, not a fault");
    assert!(
        matches!(vanished, Committed::Fenced { .. }),
        "a run that no longer exists cannot have settled, so it is refused and not acknowledged"
    );
    assert!(!held.fixtures.turn_settled(&held.turn_id).await);
    assert_eq!(
        held.fixtures.balance(&held.tenant).await,
        balance_after_reassign,
        "a report for a deleted run must not debit the wallet"
    );
    assert_eq!(
        held.fixtures.ledger_rows(&held.turn_id).await,
        lines_after_reassign,
        "a report for a deleted run must not insert usage lines"
    );

    held.fixtures.cleanup().await;
}
