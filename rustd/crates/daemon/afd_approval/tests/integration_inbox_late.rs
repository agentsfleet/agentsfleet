//! `M253_003` §2: an answer, early or late, lets the turn continue.
//!
//! Nothing expires a gate, so an answer after the deadline lands as one on
//! time does. A question's answer lands one continuation that carries the
//! answer and names the asking turn whose checkpoint its run resumes. Two
//! answers make one decision, and an archived fleet's gate takes none.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use afd_approval::{Decision, Resolution};
use afd_turns::Producer;
use afd_turns::view::{History, fleet_counters};
use tokio::sync::Barrier;

use crate::lane::{Lane, Window};
use crate::tail_watch::{NOTE, OPERATOR, next_frame, tail};

/// How long before the answer the deadline passed.
const LATE: Duration = Duration::from_hours(2);

/// An access card timed out two hours ago, then approved: the approval lands
/// the answer turn the next assignment takes.
#[tokio::test(flavor = "multi_thread")]
async fn an_approval_after_the_deadline_answers_the_turn() {
    let lane = Lane::isolated().await;
    let action = lane.seed_gate(Window::Open).await;
    lane.lapse_by(&action, LATE).await;

    let outcome = lane
        .inbox
        .resolve(action.as_str(), Decision::Approved, OPERATOR, NOTE, None)
        .await
        .expect("the resolve must not fault");

    let Resolution::Resolved(resolved) = outcome else {
        unreachable!("a late approval is an approval, got {outcome:?}");
    };
    assert_eq!(lane.status_of(&action).await, "approved");
    assert!(resolved.continuation_turn_id.is_some());
    assert!(lane.continuation_is_unsettled(&action).await, "assignable");
}

/// A `question` gate past its deadline answered "yes" lands
/// one continuation whose body carries the answer and the asking turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_answered_after_the_deadline_resumes_the_run() {
    let lane = Lane::isolated().await;
    let action = lane.seed_question(Window::Lapsed).await;

    let outcome = lane
        .inbox
        .resolve(action.as_str(), Decision::Answered, OPERATOR, "yes", None)
        .await
        .expect("the resolve must not fault");

    let Resolution::Resolved(resolved) = outcome else {
        unreachable!("a late answer is an answer, got {outcome:?}");
    };
    assert_eq!(lane.status_of(&action).await, "answered");
    let continuation = resolved
        .continuation_turn_id
        .expect("an answer continues the run");
    let asked = resolved.turn_id.expect("a question names its turn");
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &action).await,
        1
    );
    let body = lane
        .event_column(continuation.as_str(), "request_json")
        .await
        .expect("the continuation carries a body");
    let answer: af_wire::turn::QuestionAnswer<'_> =
        serde_json::from_str(&body).expect("the body is a question's answer");
    assert_eq!(answer.message, "yes");
    assert_eq!(answer.asked_turn_id, asked.as_str());
    assert_eq!(
        lane.event_column(continuation.as_str(), "resumes_turn_id")
            .await
            .as_deref(),
        Some(asked.as_str())
    );
}

/// An answer and a denial race; one wins, the other is told
/// the standing decision, and at most one continuation exists.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_answers_to_one_gate_resolve_it_once() {
    let lane = Lane::isolated().await;
    let action = lane.seed_question(Window::Lapsed).await;
    let barrier = Arc::new(Barrier::new(2));
    let spawn = |decision: Decision, detail: &'static str| {
        let inbox = lane.inbox.clone();
        let barrier = Arc::clone(&barrier);
        let action = action.clone();
        tokio::spawn(async move {
            barrier.wait().await;
            inbox
                .resolve(action.as_str(), decision, OPERATOR, detail, None)
                .await
        })
    };
    let answer = spawn(Decision::Answered, "yes");
    let deny = spawn(Decision::Denied, NOTE);
    let outcomes = [
        answer.await.expect("joins").expect("must not fault"),
        deny.await.expect("joins").expect("must not fault"),
    ];

    let won = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Resolution::Resolved(_)))
        .count();
    let lost = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Resolution::AlreadyResolved(_)))
        .count();
    assert_eq!((won, lost), (1, 1), "one decision, and one told of it");
    assert!(lane.continuations(Producer::QuestionAnswer, &action).await <= 1);
}

/// An approval after the fleet is archived is refused, and no turn is
/// written.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_an_archived_fleets_gate_is_refused() {
    let lane = Lane::isolated().await;
    let action = lane.seed_gate(Window::Open).await;
    let before = lane.event_count().await;
    lane.archive_fleet().await;

    let outcome = lane
        .inbox
        .resolve(action.as_str(), Decision::Approved, OPERATOR, NOTE, None)
        .await
        .expect("the resolve must not fault");

    assert_eq!(outcome, Resolution::FleetArchived);
    assert_eq!(lane.status_of(&action).await, "pending");
    assert_eq!(lane.event_count().await, before, "no turn written");
}

/// Sweeping an overdue gate stamps `timed_out`, writes an idempotent history-only
/// continuation receipt that populates `continued_by_turn_id` without inflating
/// `events_processed`, and announces `gate_resolved` on the live tail.
#[tokio::test(flavor = "multi_thread")]
async fn sweep_expired_records_timeout_continuation_populates_continued_by_and_announces_tail() {
    let lane = Lane::private().await;
    let mut sub = tail(&lane).await;
    let action = lane.seed_question(Window::Lapsed).await;
    let asked: Uuid7 =
        sqlx::query_scalar("SELECT turn_id FROM fleet.approvals WHERE action_id = $1")
            .bind(&action)
            .fetch_one(&mut *lane.pool.acquire().await.expect("connection"))
            .await
            .expect("question gate turn_id");
    let before = fleet_counters(&lane.pool, &lane.fleet)
        .await
        .expect("counters before sweep");

    assert_eq!(lane.inbox.sweep_expired().await.expect("first sweep"), 1);
    assert_eq!(lane.status_of(&action).await, "timed_out");

    let detail = History::new(lane.pool.clone())
        .detail(&lane.workspace, &lane.fleet, &asked)
        .await
        .expect("history detail")
        .expect("asking turn present");
    let receipt_id = detail
        .continued_by_turn_id
        .expect("timeout receipt populates continued_by_turn_id");

    let row: (String, Option<String>, Option<Uuid7>, Option<Uuid7>, bool) = sqlx::query_as(
        "SELECT status, producer, resumes_turn_id, root_turn_id, opening_counted \
         FROM loops.done_turns WHERE id = $1",
    )
    .bind(&receipt_id)
    .fetch_one(&mut *lane.pool.acquire().await.expect("connection"))
    .await
    .expect("timeout receipt row");
    assert_eq!(row.0, af_core::turn::status::RECORDED);
    assert_eq!(row.1.as_deref(), Some(Producer::GateExpired.as_str()));
    assert_eq!(row.2.as_ref(), Some(&asked));
    assert_eq!(row.3.as_ref(), Some(&asked));
    assert!(row.4, "timeout receipt does not double-count opened turns");

    let after = fleet_counters(&lane.pool, &lane.fleet)
        .await
        .expect("counters after sweep");
    assert_eq!(after.events_processed, before.events_processed);

    let frame = next_frame(&mut sub)
        .await
        .expect("gate_resolved tail frame after sweep");
    assert_eq!(
        frame.get("kind").and_then(serde_json::Value::as_str),
        Some("gate_resolved")
    );
    assert_eq!(
        frame.get("status").and_then(serde_json::Value::as_str),
        Some("timed_out")
    );
    assert_eq!(
        frame.get("turn_id").and_then(serde_json::Value::as_str),
        Some(asked.as_str())
    );
    assert_eq!(
        frame
            .get("pending_approvals")
            .and_then(serde_json::Value::as_i64),
        Some(0)
    );

    assert_eq!(
        lane.inbox.sweep_expired().await.expect("second sweep"),
        0,
        "repeat sweep is a no-op"
    );
    lane.cleanup().await;
}
