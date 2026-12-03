//! A connection-approved GitHub request resumes its turn: Run 2 holds the
//! binding, `task_start` binds the asking turn across any chain of answers,
//! and a wider request keeps each repository's own base.

use afd_approval::Requested;
use afd_fleet::run::{Committed, Verdict};
use serde_json::{Value, json};

use super::access::Live;
use super::access_consent::{
    PRIYA_MESSAGE, approve_linkwarden_and_wait, ask_connected, bind_task_from_resumed_run,
    deliver_next, priya_with_tasks, report_delivered, report_silent_waiting, run_identity,
};
use super::*;
use crate::grants::GITHUB;

// Value: protects=Priya's end-to-end flow: plain request_access(github, write, no base)
// auto-approves via the workspace's GitHub connection, Waiting raises zero fallback
// question cards, Run 2 resumes with the write binding, task_start binds against
// Turn 1 across the QuestionAnswer chain, and widening across repos with differing
// bases preserves each repo's own base; fails_when=connection approval is skipped, a
// phantom question card is inserted, task_start refuses the resumed waiting turn, or
// widening drops an earlier repository's base; seam=RunService::request_access +
// Runs::commit_report + delivery + DurableTasks::interpret over live Postgres and NATS.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connected_github_request_approves_resumes_binds_task_and_widens() {
    let fixtures = Fixtures::create().await;
    let live = priya_with_tasks(&fixtures).await;
    approve_without_a_question_card(&fixtures, &live).await;

    let (run2_id, run2_fence) = resume_with_the_binding(&fixtures, &live).await;
    bind_task_from_resumed_run(
        &fixtures,
        &live.ready.runner,
        &run2_id,
        run2_fence,
        &live.ready.turn_id,
    )
    .await;

    assert_widened_scope(
        &fixtures,
        &live.ready.fleet,
        &live.ready.runner,
        run2_id,
        run2_fence,
    )
    .await;

    fixtures.cleanup().await;
}

/// Asks for write access from Run 1, which the connection approves, and
/// reports Run 1 `Waiting` without raising a question card.
async fn approve_without_a_question_card(fixtures: &Fixtures, live: &Live) {
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("run 1 fence");
    let first = ask_connected(
        fixtures,
        &live.ready.runner,
        live.run_id(),
        fence,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"})),
    )
    .await;
    assert!(
        matches!(
            first.requested,
            Requested::Raised {
                reopened_revoked: false,
                ..
            }
        ),
        "{first:?}"
    );
    assert!(first.approved_by_connection);

    let settled = report_silent_waiting(fixtures, live).await;
    assert!(matches!(settled, Committed::Settled { .. }), "{settled:?}");
    let question_cards: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fleet.approval_gates WHERE turn_id = $1 AND gate_type = $2",
    )
    .bind(&live.ready.turn_id)
    .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("question card count");
    assert_eq!(question_cards, 0, "no phantom question card on Waiting");
}

/// Delivers Run 2, asserts it holds the approved write binding, and returns
/// its identity.
async fn resume_with_the_binding(fixtures: &Fixtures, live: &Live) -> (Uuid7, u64) {
    let (_, run2) = deliver_next(
        fixtures,
        &live.ready,
        "the admitted answer turn is selectable",
        "Run 2 is delivered",
    )
    .await;
    let binding = run2
        .pointer("/policy/repository_binding")
        .expect("Run 2 holds the approved repository_binding");
    assert_eq!(binding["repositories"], json!(["agentsfleet/linkwarden"]));
    assert_eq!(binding["access"], json!("write"));

    let run2_id = Uuid7::parse(
        run2.get("run_id")
            .and_then(Value::as_str)
            .expect("run 2 id"),
    )
    .expect("run 2 uuid");
    let run2_fence = run2
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("run 2 fence");
    (run2_id, run2_fence)
}

/// Widens the approved GitHub grant to a second repository with its own base
/// and verifies the stored scope keeps the earlier repository unpinned.
async fn assert_widened_scope(
    fixtures: &Fixtures,
    fleet: &Uuid7,
    runner: &Uuid7,
    run_id: Uuid7,
    fence: u64,
) {
    let widened = ask_connected(
        fixtures,
        runner,
        run_id,
        fence,
        GITHUB,
        Some(json!({
            "repositories": ["agentsfleet/docs"],
            "access": "write",
            "base": "main",
        })),
    )
    .await;
    assert!(widened.approved_by_connection);
    let stored_scope: Value = sqlx::query_scalar(
        "SELECT scope FROM connector.integration_grants WHERE fleet_id = $1 AND service = $2",
    )
    .bind(fleet)
    .bind(GITHUB)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("widened grant scope");
    assert_eq!(
        stored_scope,
        json!({
            "repositories": ["agentsfleet/linkwarden", "agentsfleet/docs"],
            "access": "write",
            "bases": {"agentsfleet/docs": "main"},
        })
    );
}

// Value: protects=repeated access requests without a checkpoint deliver the
// originating human turn in history and as server-derived RunPayload.task_source
// so task_start binds Turn 1 across any chain length; fails_when=resumes_turn_id
// stops at an intermediate continuation turn; seam=RunService::request_access +
// delivery + DurableTasks::interpret over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chained_access_continuations_preserve_originating_human_turn_for_task_start() {
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let live = priya_with_tasks(&fixtures).await;
    let model = attach_decision_model(&fixtures, &live.ready).await;
    approve_linkwarden_and_wait(&fixtures, &live).await;

    let (_, run2) = deliver_next(
        &fixtures,
        &live.ready,
        "Run 2 selectable",
        "Run 2 delivered",
    )
    .await;
    let (run2_id, fence2) = run_identity(&run2);
    let second = ask_connected(
        &fixtures,
        &live.ready.runner,
        run2_id.clone(),
        fence2,
        GITHUB,
        Some(json!({"repositories": ["agentsfleet/docs"], "access": "write"})),
    )
    .await;
    assert!(second.approved_by_connection);
    report_delivered(&fixtures, &live.ready, &run2_id, Verdict::Waiting).await;

    let (_, run3) = deliver_next(
        &fixtures,
        &live.ready,
        "Run 3 selectable",
        "Run 3 delivered",
    )
    .await;
    assert_originating_turn(&run3, &live.ready.turn_id);
    let (run3_id, fence3) = run_identity(&run3);
    bind_task_from_resumed_run(
        &fixtures,
        &live.ready.runner,
        &run3_id,
        fence3,
        &live.ready.turn_id,
    )
    .await;

    decision::select(&fixtures, &live.ready.runner, None).await;
    model.finish().await.expect("decision model cleaned up");
    fixtures.cleanup().await;
}

/// Asserts `run` carries Priya's Turn 1 first in its history and as its
/// server-derived `task_source`.
fn assert_originating_turn(run: &Value, turn: &Uuid7) {
    let origin = run
        .get("history")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .expect("Run 3 carries originating turn in history");
    assert_eq!(origin.get("actor"), Some(&json!("steer:user_priya")));
    assert_eq!(origin.get("message"), Some(&json!(PRIYA_MESSAGE)));
    assert_eq!(
        run.get("task_source"),
        Some(&json!({
            "turn_id": turn.as_str(),
            "bytes": PRIYA_MESSAGE.len(),
        }))
    );
}

/// Attaches a reviewed decision model to `ready.runner` and funds `ready.tenant`
/// so delivered runs carry `decision` and server-derived `task_source`.
async fn attach_decision_model(
    fixtures: &Fixtures,
    ready: &Ready,
) -> afd_admin::test_util::DecisionModelFixture {
    fixtures
        .seed_wallet(&ready.tenant, crate::report_seed::DEEP_POOL)
        .await;
    let model = afd_admin::test_util::DecisionModelFixture::create(&fixtures.database)
        .await
        .expect("reviewed decision model fixture");
    decision::select(fixtures, &ready.runner, Some(&model.model.id)).await;
    model
}
