//! `M253_003` §1: a run that asked the person settles its turn `waiting` and
//! raises a `question` gate on it, in the report's own transaction.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_fleet::run::{Committed, Terminal, Verdict};

use crate::report_commit::report;
use crate::report_seed::{Held, held, held_in};
use crate::rows::Row;
use crate::support::Fixtures;

/// The question the run asked.
const QUESTION: &str = "Ship it?";

async fn commit_waiting_question(held: &Held) {
    let runs = held.fixtures.runs_with_dead_bus();
    let run = runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await
        .expect("the run load must reach the datastore")
        .expect("the seeded run belongs to the seeded runner");
    let mut waiting = report(
        &held.issued.run_id,
        &held.runner,
        &run,
        (&held.run_key, &held.pricing),
        QUESTION,
        held.now,
    );
    waiting.outcome = Terminal {
        verdict: Verdict::Waiting,
        ..waiting.outcome
    };
    let committed = runs
        .commit_report(waiting)
        .await
        .expect("the report must reach the datastore");
    assert!(matches!(committed, Committed::Settled { .. }));
}

/// Dimension 1.1: a run ending on `ask_user` leaves one `question` gate for
/// its turn, pending and naming the question, and the turn `waiting`. The
/// checkpoint at the asking call is the runner's, proven by its own suite.
#[tokio::test]
async fn an_ask_user_ending_writes_a_question_gate() {
    let held = held().await;
    commit_waiting_question(&held).await;
    assert_eq!(
        held.fixtures
            .text(Row::Turn(&held.turn_id), "status")
            .await
            .as_deref(),
        Some(af_core::turn::status::WAITING)
    );
    let gates: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT approval_type, status, summary FROM fleet.approvals \
         WHERE fleet_id = $1 AND turn_id = $2",
    )
    .bind(&held.fleet)
    .bind(&held.turn_id)
    .fetch_all(&mut *held.fixtures.database.acquire().await.expect("database"))
    .await
    .expect("the gates read");
    assert_eq!(
        gates,
        vec![(
            afd_api_wire::approval::GATE_TYPE_QUESTION.to_owned(),
            afd_api_wire::approval::status::PENDING.to_owned(),
            QUESTION.to_owned(),
        )]
    );
    held.fixtures.cleanup().await;
}

/// Raising a question gate atomically arms `approval_sweep` in the report's
/// own transaction (`ISO-2` private database so no sibling row can satisfy it).
#[tokio::test]
async fn raising_a_question_gate_atomically_arms_approval_sweep() {
    let held = held_in(Fixtures::create_isolated().await).await;
    let before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.timers WHERE workspace_id IS NULL \
         AND timer_type = 'approval_sweep' AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .fetch_one(&mut *held.fixtures.database.acquire().await.expect("database"))
    .await
    .expect("count before");
    assert_eq!(before, 0, "private database starts with no armed sweep");

    commit_waiting_question(&held).await;
    let (gate_expires, timer_fire_at): (jiff_sqlx::Timestamp, Option<jiff_sqlx::Timestamp>) =
        sqlx::query_as(
            "SELECT g.expires_at, \
                    (SELECT fire_at FROM loops.timers WHERE workspace_id IS NULL \
                      AND timer_type = 'approval_sweep' AND cancelled_at IS NULL AND fired_at IS NULL) \
               FROM fleet.approvals g WHERE g.fleet_id = $1 AND g.turn_id = $2",
        )
        .bind(&held.fleet)
        .bind(&held.turn_id)
        .fetch_one(&mut *held.fixtures.database.acquire().await.expect("database"))
        .await
        .expect("reading question gate and armed sweep");
    assert_eq!(
        timer_fire_at.map(jiff_sqlx::Timestamp::to_jiff),
        Some(gate_expires.to_jiff()),
        "raising a question gate must atomically arm approval_sweep at gate.expires_at"
    );
    held.fixtures.cleanup().await;
}
