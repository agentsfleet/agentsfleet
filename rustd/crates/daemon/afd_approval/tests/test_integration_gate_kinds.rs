//! Each gate kind against each way a gate ends that no other file pairs it with: a
//! denial, a new message, a Stop of a turn, and a fleet delete. A question and an access card each
//! hang from the turn whose run waits on them.
//!
//! Named `test_integration_*`; `make test-integration` runs them.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_api_wire::approval::status;
use afd_approval::{Decision, Resolution, Resolved};
use afd_turns::Producer;
use afd_turns::view::History;
use afd_turns::view::stop::Stop;
use sqlx::Connection as _;

use crate::lane::{DELETE_FLEET, LOCK_FLEET, Lane, Window};
use crate::tail_watch::{NOTE, OPERATOR, next_frame, tail};

/// The first answer to `action`, which wins.
async fn deny(lane: &Lane, action: &af_core::id::Uuid7) -> Resolved {
    let outcome = lane
        .inbox
        .resolve(action.as_str(), Decision::Denied, OPERATOR, NOTE, None)
        .await
        .expect("the resolve must not fault");
    match outcome {
        Resolution::Resolved(resolved) => resolved,
        other => unreachable!("the first answer wins, got {other:?}"),
    }
}

/// A denied question is closed and continues nothing: no answer reaches the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_denied_question_continues_nothing() {
    let lane = Lane::isolated().await;
    let question = lane.seed_question(Window::Open).await;

    let resolved = deny(&lane, &question).await;

    assert_eq!(
        resolved.continuation_turn_id, None,
        "a denial continues nothing"
    );
    assert_eq!(lane.status_of(&question).await, status::DENIED);
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &question)
            .await,
        0,
        "no answer turn"
    );
}

/// A person who sends something else instead of an answer closes the question, and an
/// open chat hears it. An access card stays: a message does not decide access.
#[tokio::test(flavor = "multi_thread")]
async fn a_persons_new_message_closes_the_open_question_and_no_access_card() {
    let lane = Lane::isolated().await;
    let (question, asked) = lane.waiting_question().await;
    let card = lane.seed_gate(Window::Open).await;
    let mut chat = tail(&lane).await;

    lane.send("steer:fixture").await;

    assert_eq!(lane.status_of(&question).await, status::ARCHIVED);
    assert_eq!(
        lane.gate_column(&question, "resolution->>'by'").await,
        "system:new_message"
    );
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &question)
            .await,
        0,
        "the message is its own turn, not the question's answer"
    );
    assert_eq!(lane.status_of(&card).await, status::PENDING);
    let frame = next_frame(&mut chat)
        .await
        .expect("an open chat hears the question close");
    let field = |name: &str| frame.get(name).cloned().unwrap_or_default();
    assert_eq!(field("kind"), "gate_resolved");
    assert_eq!(field("status"), status::ARCHIVED);
    assert_eq!(field("turn_id"), asked.as_str());
    assert_eq!(field("pending_approvals"), 1, "the access card still waits");
}

/// Another fleet's message is not the person changing their mind, so the question waits on.
#[tokio::test(flavor = "multi_thread")]
async fn another_fleets_message_leaves_the_question_open() {
    let lane = Lane::isolated().await;
    let (question, _asked) = lane.waiting_question().await;

    lane.send(&afd_turns::view::fleet_actor(&lane.workspace))
        .await;

    assert_eq!(lane.status_of(&question).await, status::PENDING);
}

/// A run that asked has already settled, so Stop has nothing to cancel: it closes the
/// question and leaves the turn's history as it was. A second Stop answers the same.
/// An access card on the same turn stays open: its grant is a person's to decide.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_of_a_waiting_turn_closes_its_question_once() {
    let lane = Lane::isolated().await;
    let (question, asked) = lane.waiting_question().await;
    let card = lane.seed_gate(Window::Open).await;
    lane.gate_turn(&card, Some(&asked)).await;
    let history = History::new(lane.pool.clone());
    let stop = async || {
        history
            .stop(&lane.workspace, &lane.fleet, &asked)
            .await
            .expect("the Stop commits")
            .expect("the turn exists")
            .stop
    };

    assert_eq!(
        stop().await,
        Stop::Cancelled {
            running: false,
            runs: Vec::new(),
            turns: 0,
            approvals: 1,
        }
    );
    assert_eq!(lane.status_of(&question).await, status::ARCHIVED);
    assert_eq!(lane.status_of(&card).await, status::PENDING);
    assert_eq!(stop().await, Stop::AlreadyCancelled);
    assert_eq!(
        lane.event_column(asked.as_str(), "status").await.as_deref(),
        Some(af_core::turn::status::WAITING)
    );
}

/// A Stop closes the question its turn asked and continues nothing; an access card
/// another turn waits on stays pending.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_closes_its_turns_question_and_leaves_another_turns_card_pending() {
    let lane = Lane::isolated().await;
    let asking = lane.queued_turn().await;
    let question = lane.seed_question(Window::Open).await;
    lane.gate_turn(&question, Some(&asking)).await;
    let card = lane.seed_gate(Window::Open).await;

    let stopped = History::new(lane.pool.clone())
        .stop(&lane.workspace, &lane.fleet, &asking)
        .await
        .expect("the Stop commits")
        .expect("the turn exists");

    assert!(
        matches!(stopped.stop, Stop::Cancelled { approvals: 1, .. }),
        "the Stop closes its turn's question and nothing else: {:?}",
        stopped.stop
    );
    assert_eq!(lane.status_of(&question).await, status::ARCHIVED);
    assert_eq!(
        lane.gate_column(&question, "resolution->>'by'").await,
        "system:stop"
    );
    assert_eq!(
        lane.continuations(Producer::QuestionAnswer, &question)
            .await,
        0,
        "a stopped question is answered by nobody"
    );
    assert_eq!(lane.status_of(&card).await, status::PENDING);
}

/// A fleet delete takes its access cards and questions with it, and a later answer
/// finds no gate.
#[tokio::test(flavor = "multi_thread")]
async fn a_fleet_delete_takes_its_cards_and_questions_with_it() {
    let lane = Lane::isolated().await;
    let card = lane.seed_gate(Window::Open).await;
    let question = lane.seed_question(Window::Open).await;

    let mut connection = lane.pool.acquire().await.expect("a connection");
    let mut deleting = connection.begin().await.expect("delete's transaction");
    sqlx::query(LOCK_FLEET)
        .bind(&lane.fleet)
        .fetch_one(&mut *deleting)
        .await
        .expect("delete holds the fleet");
    sqlx::query(DELETE_FLEET)
        .bind(&lane.fleet)
        .bind(&lane.workspace)
        .fetch_one(&mut *deleting)
        .await
        .expect("the delete runs");
    deleting.commit().await.expect("the delete commits");

    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM fleet.approvals WHERE fleet_id = $1")
        .bind(&lane.fleet)
        .fetch_one(&mut *lane.pool.acquire().await.expect("a connection"))
        .await
        .expect("the gates read");
    assert_eq!(left, 0, "the delete cascades to every gate");
    let fleet = lane.fleet.to_string();
    for (gate, decision) in [(&card, Decision::Approved), (&question, Decision::Answered)] {
        let outcome = lane
            .inbox
            .resolve(gate.as_str(), decision, OPERATOR, NOTE, Some(&fleet))
            .await
            .expect("the resolve answers");
        assert!(
            matches!(outcome, Resolution::NotFound),
            "{}: {outcome:?}",
            decision.as_str()
        );
    }
}
