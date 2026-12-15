//! Postgres fixtures and lock-overlap helpers for `approval_and_settle_races`.

use std::borrow::Cow;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::report::Outcome;
use afd_approval::{Decision, GrantKind, Inbox, IntegrationGrants, Requested, Resolution, Wanted};
use afd_fleet::run::{Committed, Terminal, Verdict};

use super::super::{
    decisions::stop_reports::{run_report, start_one_task},
    fixture::Case,
    report_settlement::request,
};

pub(super) async fn archive_interpreted_chat_turn(case: &Case, answer: &str) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("UPDATE loops.active_turns SET interpreted_at = now() WHERE id = $1")
        .bind(&case.held.turn_id)
        .execute(&mut *db)
        .await
        .expect("mark interpreted");
    let closed = case
        .held
        .runs
        .mark_terminal(
            &mut db,
            &case.scope.fleet_id,
            &case.held.turn_id,
            Terminal {
                verdict: Verdict::Succeeded,
                response_text: answer,
                tokens: 0,
                wall_ms: 0,
                tool_calls: None,
            },
        )
        .await
        .expect("archive interpreted chat turn while chat run is live");
    assert!(closed.is_some(), "source turn moved into done_turns");
}

pub(super) async fn commit_succeeded_chat_report(case: &Case, reply: &str) -> Committed {
    let reported = case
        .held
        .runs
        .load_for_report(&case.held.run_key, &case.held.runner)
        .await
        .expect("load active chat run")
        .expect("chat run active");
    let pricing = case.held.fixtures.pricing(&case.held.run_key).await;
    let now = case.held.fixtures.metered_since(&case.scope.fleet_id).await;
    let mut report = crate::report_commit::report(
        &case.held.run_key,
        &case.held.runner,
        &reported,
        (&case.held.run_key, &pricing),
        reply,
        now,
    );
    report.outcome = Terminal {
        verdict: Verdict::Succeeded,
        ..report.outcome
    };
    case.held
        .runs
        .commit_report(report)
        .await
        .expect("commit chat report")
}

pub(super) async fn chat_settlement_state(
    case: &Case,
) -> (String, Option<Uuid7>, Option<Uuid7>, String) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let run_status: String = sqlx::query_scalar("SELECT status FROM loops.runs WHERE id = $1")
        .bind(&case.held.run_key)
        .fetch_one(&mut *db)
        .await
        .expect("run status");
    let lane: (Option<Uuid7>, Option<Uuid7>, String) = sqlx::query_as(
        "SELECT active_run_id, active_connection_id, status FROM loops.threads WHERE id = $1",
    )
    .bind(&case.scope.fleet_id)
    .fetch_one(&mut *db)
    .await
    .expect("chat lane");
    (run_status, lane.0, lane.1, lane.2)
}

pub(super) async fn archived_turn_answer(case: &Case) -> (String, Option<String>) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query_as("SELECT status, answer_text FROM loops.done_turns WHERE id = $1")
        .bind(&case.held.turn_id)
        .fetch_one(&mut *db)
        .await
        .expect("done_turns answer")
}

pub(super) async fn report_waiting(case: &Case, text: &'static str) {
    let mut waiting = request(case, None);
    waiting.outcome = Outcome::Waiting;
    waiting.response_text = Cow::Borrowed(text);
    run_report(case, &case.tasks, &waiting).await;
}

pub(super) async fn approval_action_for_held_turn(case: &Case) -> Uuid7 {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query_scalar("SELECT action_id FROM fleet.approvals WHERE fleet_id = $1 AND turn_id = $2")
        .bind(&case.scope.fleet_id)
        .bind(&case.held.turn_id)
        .fetch_one(&mut *db)
        .await
        .expect("question card on task turn")
}

pub(super) async fn raise_secret_card(case: &Case, name: &str) -> Uuid7 {
    let grants = IntegrationGrants::new(case.held.fixtures.database.clone(), Entropy::new());
    let raised = grants
        .request(
            &case.scope.workspace_id,
            &case.scope.fleet_id,
            Wanted {
                name,
                kind: GrantKind::Secret,
                scope: None,
                turn: &case.held.turn_id,
                call: None,
                connection_consent: false,
            },
            case.held.now,
        )
        .await
        .expect("raise grant card");
    let Requested::Raised { action, .. } = raised else {
        unreachable!("expected Raised, got {raised:?}");
    };
    action
}

pub(super) async fn resolve_card(
    case: &Case,
    action_id: &str,
    decision: Decision,
    actor: &str,
    text: &str,
) -> Uuid7 {
    let inbox = Inbox::new(
        case.held.fixtures.database.clone(),
        case.held.fixtures.bus().clone(),
        case.turns.clone(),
    );
    let Resolution::Resolved(resolved) = inbox
        .resolve(
            action_id,
            decision,
            actor,
            text,
            Some(case.scope.fleet_id.as_str()),
        )
        .await
        .expect("resolve card")
    else {
        unreachable!("expected Resolved");
    };
    resolved.continuation_turn_id.expect("continuation turn")
}

pub(super) async fn continuation_row(
    case: &Case,
    id: &Uuid7,
) -> (Uuid7, Option<Uuid7>, Option<i64>, Option<Uuid7>, String) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query_as(
        "SELECT thread_id, durable_task_id, durable_task_generation, resumes_turn_id, producer \
         FROM loops.active_turns WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await
    .expect("read admitted continuation turn")
}

pub(super) async fn task_state(case: &Case, task_id: &Uuid7) -> (String, i64, bool) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let (status, generation): (String, i64) =
        sqlx::query_as("SELECT status, generation FROM fleet.tasks WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("read task state");
    let ready_set: bool =
        sqlx::query_scalar("SELECT ready_at IS NOT NULL FROM loops.threads WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("read task lane readiness");
    (status, generation, ready_set)
}

pub(super) async fn start_and_bind_task_turn(case: &Case, tag: &str) -> Uuid7 {
    let task_id = start_one_task(case, tag).await;
    case.attach(&task_id).await;
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("DELETE FROM loops.active_turns WHERE durable_task_id = $1 AND id <> $2")
        .bind(&task_id)
        .bind(&case.held.turn_id)
        .execute(&mut *db)
        .await
        .expect("clear synthetic initial continuation");
    sqlx::query(
        "UPDATE loops.active_turns \
         SET thread_id = $1, durable_task_id = $1, durable_task_generation = 1 \
         WHERE id = $2",
    )
    .bind(&task_id)
    .bind(&case.held.turn_id)
    .execute(&mut *db)
    .await
    .expect("bind held turn onto task lane");
    task_id
}

pub(super) async fn hold_task_thread_lock(
    case: &Case,
    task_id: &Uuid7,
) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    let mut conn = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("acquire blocker conn");
    sqlx::query("BEGIN")
        .execute(&mut *conn)
        .await
        .expect("begin tx");
    sqlx::query("SELECT id FROM loops.threads WHERE id = $1 FOR NO KEY UPDATE")
        .bind(task_id)
        .fetch_one(&mut *conn)
        .await
        .expect("hold task thread lock");
    conn
}

pub(super) async fn release_task_blocked_gen_two(
    conn: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
    task_id: &Uuid7,
) {
    sqlx::query("UPDATE fleet.tasks SET status = 'blocked', generation = 2 WHERE id = $1")
        .bind(task_id)
        .execute(&mut **conn)
        .await
        .expect("bump generation under lock");
    sqlx::query(
        "UPDATE loops.threads SET active_run_id = NULL, active_connection_id = NULL, \
         run_expires_at = now() - interval '1 second', ready_at = NULL WHERE id = $1",
    )
    .bind(task_id)
    .execute(&mut **conn)
    .await
    .expect("release task lane");
    sqlx::query("COMMIT")
        .execute(&mut **conn)
        .await
        .expect("commit transition");
}

pub(super) async fn wait_for_blocked_thread_lock(database: &afd_db::Db) {
    let mut db = database.acquire().await.expect("observer db");
    for _ in 0..80 {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
             WHERE wait_event_type = 'Lock' AND query LIKE '%Admits one message%')",
        )
        .fetch_one(&mut *db)
        .await
        .expect("check pg_stat_activity");
        if waiting {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    unreachable!("Inbox::resolve never queued behind loops.threads lock");
}
