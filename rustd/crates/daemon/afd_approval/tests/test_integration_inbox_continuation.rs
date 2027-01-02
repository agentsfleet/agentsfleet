//! Each answer creates one continuation on Postgres and leaves its asking turn intact.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::id::Uuid7;
use afd_approval::{Decision, Resolution};
use afd_turns::Producer;
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::lane::Lane;

/// Who answers, when a test needs an operator.
const OPERATOR: &str = "human:fixture";
const OTHER_OPERATOR: &str = "human:somebody-else";

/// The note an operator leaves.
const NOTE: &str = "looks right";

/// An approval lands an answer turn that resumes the waiting run and tells it
/// the access was approved.
#[tokio::test(flavor = "multi_thread")]
async fn an_approved_gate_lands_a_continuation_naming_what_it_resumes() {
    let lane = Lane::isolated().await;
    let action = lane.seed_gate().await;

    let outcome = lane
        .inbox
        .resolve(action.as_str(), Decision::Approved, OPERATOR, NOTE, None)
        .await
        .expect("the resolve must not fault");

    let resolved = match outcome {
        Resolution::Resolved(resolved) => resolved,
        other => unreachable!("the first answer wins, got {other:?}"),
    };
    let continuation = resolved
        .continuation_turn_id
        .expect("an approval continues the run it unblocked");

    let actor = lane
        .event_column(continuation.as_str(), "actor")
        .await
        .expect("a continuation row carries an actor");
    let kind = lane
        .event_column(continuation.as_str(), "event_type")
        .await
        .expect("a continuation row carries a type");
    let resumes = lane
        .event_column(continuation.as_str(), "resumes_turn_id")
        .await;

    // The chain reads forward: the blocked row says what stopped, and this one
    // says what it resumed from — so a reader never joins back through the gate
    // table to reconstruct the history.
    let held = resolved
        .turn_id
        .as_ref()
        .map(Uuid7::as_str)
        .expect("a gate raised on a run names the event it held");
    assert_eq!(actor, format!("continuation:{held}"));
    assert_eq!(kind, "continuation");
    assert_eq!(resumes.as_deref(), Some(held));
    let body = lane
        .event_column(continuation.as_str(), "request_json")
        .await
        .expect("an answer turn carries a body");
    let answer: af_wire::turn::QuestionAnswer<'_> =
        serde_json::from_str(&body).expect("the body is a question's answer");
    assert_eq!(answer.message, "approved");
    assert_eq!(answer.asked_turn_id, held);
}

/// A re-answered gate does not continue the run twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_answer_does_not_continue_the_run_again() {
    let lane = Lane::isolated().await;
    let action = lane.seed_gate().await;
    let first = lane
        .inbox
        .resolve(action.as_str(), Decision::Approved, OPERATOR, NOTE, None)
        .await
        .expect("the approval can be recorded");
    let Resolution::Resolved(winner) = first else {
        unreachable!("the approval wins, got {first:?}");
    };
    let after_first = lane.event_count().await;
    let second = lane
        .inbox
        .resolve(
            action.as_str(),
            Decision::Denied,
            OTHER_OPERATOR,
            NOTE,
            None,
        )
        .await
        .expect("the denial reads the standing approval");
    assert_eq!(second, Resolution::AlreadyResolved(winner));
    assert_eq!(after_first, lane.event_count().await);
}

/// The negative half — answering a gate leaves the waiting row alone.
#[tokio::test(flavor = "multi_thread")]
async fn resolving_a_gate_does_not_reopen_the_turn_that_waited() {
    let lane = Lane::isolated().await;
    let action = lane.seed_gate().await;
    let waited = Uuid7::parse(&lane.gate_column(&action, "turn_id").await)
        .expect("the card names the turn that waits on it");
    let row_before = waiting_row(&lane, &waited).await;
    let before = lane.event_count().await;

    lane.inbox
        .resolve(action.as_str(), Decision::Approved, OPERATOR, NOTE, None)
        .await
        .expect("the resolve must not fault");

    // The answer is a new row and the only new one; the waiting row keeps the
    // status and settlement it had, so the history still shows a person was
    // asked.
    assert_eq!(lane.event_count().await, before + 1, "one answer turn");
    assert_eq!(
        waiting_row(&lane, &waited).await,
        row_before,
        "answering a gate never rewrites the turn that waited"
    );
}

/// The waiting turn's status and settlement instant, as text.
async fn waiting_row(lane: &Lane, turn: &Uuid7) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT status, NULL::text AS settled_at FROM loops.active_turns WHERE id = $1 \
         UNION ALL \
         SELECT status, settled_at::text FROM loops.done_turns WHERE id = $1",
    )
    .bind(turn)
    .fetch_one(&mut *lane.pool.acquire().await.expect("the lane must answer"))
    .await
    .expect("the waiting turn is readable")
}

// Value: protects=a gate stays answerable when the durable queue is full,
// fails_when=the decision commits before admission, seam=Inbox::resolve on Postgres.
#[tokio::test(flavor = "multi_thread")]
async fn answer_is_atomic_with_continuation() {
    let lane = Lane::isolated().await;
    let (action, asked) = lane.waiting_question().await;
    let key = action.as_str();
    let history = waiting_row(&lane, &asked).await;
    let refused = lane
        .full_inbox()
        .resolve(key, Decision::Answered, OPERATOR, NOTE, None)
        .await
        .expect_err("the continuation cannot fit");
    assert_eq!(refused.code(), af_core::error_code::INTERNAL_DB_UNAVAILABLE);
    assert!(refused.is_datastore_unavailable());
    assert_eq!(lane.status_of(&action).await, "pending");
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &action).await,
        0
    );

    // Drop the successful response. A fresh inbox must find the committed
    // answer even if the retry has no admission capacity and gives a new answer.
    lane.inbox
        .resolve(key, Decision::Answered, OPERATOR, NOTE, None)
        .await
        .expect("the retry can admit the continuation");
    lane.assert_atomic_continuation(&action).await;
    assert!(lane.continuation_is_unsettled(&action).await);
    let replay = lane
        .full_inbox()
        .resolve(key, Decision::Answered, OTHER_OPERATOR, "new", None)
        .await
        .expect("a replay needs no capacity");
    let Resolution::AlreadyResolved(stored) = replay else {
        unreachable!("the first committed answer stands, got {replay:?}");
    };
    assert_eq!(stored.resolved_by, OPERATOR);
    assert_eq!(stored.detail, NOTE);
    let continuation = stored.continuation_turn_id.expect("committed answer");
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &action).await,
        1
    );
    assert_eq!(
        lane.event_column(continuation.as_str(), "resumes_turn_id")
            .await,
        Some(asked.to_string())
    );
    assert_eq!(waiting_row(&lane, &asked).await, history);
}

// Value: protects=both access decisions reach the waiting turn together with
// the gate change, fails_when=one decision commits alone, seam=Inbox::resolve.
#[tokio::test]
async fn an_access_decision_rolls_back_if_its_answer_cannot_land() {
    let lane = Lane::isolated().await;
    for decision in [Decision::Approved, Decision::Denied] {
        let action = lane.seed_gate().await;
        let before = lane.event_count().await;
        let refused = lane
            .full_inbox()
            .resolve(action.as_str(), decision, OPERATOR, NOTE, None)
            .await
            .expect_err("the continuation cannot fit");
        assert_eq!(refused.code(), af_core::error_code::INTERNAL_DB_UNAVAILABLE);
        assert_eq!(lane.status_of(&action).await, "pending");
        assert_eq!(lane.event_count().await, before);
        let retry = lane
            .inbox
            .resolve(action.as_str(), decision, OPERATOR, NOTE, None)
            .await
            .expect("the retry has capacity");
        let Resolution::Resolved(winner) = retry else {
            unreachable!("the retry wins, got {retry:?}");
        };
        lane.assert_atomic_continuation(&action).await;
        let replay = lane
            .full_inbox()
            .resolve(action.as_str(), decision, OTHER_OPERATOR, NOTE, None)
            .await
            .expect("a replay reads the first answer");
        assert!(winner.continuation_turn_id.is_some());
        assert_eq!(replay, Resolution::AlreadyResolved(winner));
        assert_eq!(lane.event_count().await, before + 1);
    }
}

// Value: protects=one asking turn per action, fails_when=a collision consumes
// a second question before or after admission, seam=Inbox::resolve on Postgres.
#[tokio::test]
async fn an_existing_continuation_cannot_answer_a_different_turn() {
    let first = Lane::isolated().await;
    let second = Lane::isolated().await;
    let (action, asked) = first.waiting_question().await;
    first.seed_question_for(&action).await;
    first.gate_turn(&action, Some(&asked)).await;
    first
        .inbox
        .resolve(action.as_str(), Decision::Answered, OPERATOR, NOTE, None)
        .await
        .expect("two cards for one turn share one answer");

    let same_fleet = first.seed_question().await;
    let cross_fleet = first.seed_question().await;
    let mixed = first.seed_gate().await;
    for (lane, key, scope, waiting, landed) in [
        (&first, &same_fleet, None, 2, 0),
        (&second, &cross_fleet, None, 2, 0),
        (&first, &mixed, None, 2, 0),
        (&second, &action, Some(&second.fleet), 1, 1),
        (&first, &action, Some(&first.fleet), 1, 1),
    ] {
        lane.seed_question_for(key).await;
        if key == &mixed {
            let turn = lane.asking_turn().await;
            lane.gate_turn(key, Some(&turn)).await;
        }
        let before = lane.event_count().await;
        let fleet = scope.map(Uuid7::as_str);
        let refused = lane
            .inbox
            .resolve(key.as_str(), Decision::Answered, OPERATOR, NOTE, fleet)
            .await
            .expect_err("one action cannot resume two turns");
        assert_eq!(
            refused.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
        assert!(!refused.is_datastore_unavailable());
        assert_eq!(lane.event_count().await, before);
        let count = lane.continuations(Producer::QuestionAnswer, key).await;
        assert_eq!(count, landed);
        assert_eq!(pending_cards(lane, key, scope).await, waiting);
    }
}

async fn pending_cards(lane: &Lane, key: &Uuid7, scope: Option<&Uuid7>) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM fleet.approvals WHERE action_id = $1 AND resolved_at IS NULL
         AND (fleet_id = $2 OR $2 IS NULL)",
    )
    .bind(key)
    .bind(scope)
    .fetch_one(&mut *lane.connection().await)
    .await
    .expect("pending cards")
}

// Value: protects=all concurrent answers observe one decision and one
// continuation, fails_when=a loser misses or rewrites the winner's turn,
// seam=Inbox::resolve on a contended Postgres gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_answers_share_one_committed_continuation() {
    const CALLERS: usize = 100;
    let lane = Lane::isolated().await;
    let action = lane.seed_gate().await;
    let start = Arc::new(Barrier::new(CALLERS));
    let active = Arc::new(AtomicUsize::new(0));
    let mut callers = JoinSet::new();
    for index in 0..CALLERS {
        let barrier = Arc::clone(&start);
        let in_flight = Arc::clone(&active);
        let inbox = lane.inbox.clone();
        let action = action.clone();
        callers.spawn(async move {
            let decision = if index.is_multiple_of(2) {
                Decision::Approved
            } else {
                Decision::Denied
            };
            barrier.wait().await;
            let count = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            let result = inbox
                .resolve(action.as_str(), decision, OPERATOR, NOTE, None)
                .await;
            in_flight.fetch_sub(1, Ordering::SeqCst);
            (count, result.expect("the decision is readable"))
        });
    }
    let mut peak = 0;
    let mut winners = Vec::new();
    let mut replays = Vec::new();
    while let Some(result) = callers.join_next().await {
        let (count, outcome) = result.expect("the caller joined");
        peak = peak.max(count);
        match outcome {
            Resolution::Resolved(row) => winners.push(row),
            Resolution::AlreadyResolved(row) => replays.push(row),
            other => unreachable!("the fixture is answerable, got {other:?}"),
        }
    }
    assert!(peak > 1);
    assert_eq!(winners.len(), 1);
    let winner = winners.pop().expect("one answer won");
    assert!(winner.continuation_turn_id.is_some());
    assert_eq!(replays.len(), CALLERS - 1);
    assert!(replays.iter().all(|row| row == &winner));
    let count = lane.continuations(Producer::QuestionAnswer, &action).await;
    assert_eq!(count, 1);
    lane.assert_atomic_continuation(&action).await;
}
