//! Ledger assignments use real runtime-role transactions and a bus that never answers.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "a failed fixture precondition fails the test"
)]

use std::time::Duration;

use af_core::id::Uuid7;
use afd_fleet::run::{Acquired, Runs};
use jiff_sqlx::ToSqlx as _;
use sqlx::Connection as _;

use crate::{seed::seeded_parts, support::Fixtures};

mod claim_fast_path;
mod contention;
mod delivery;
mod lost_rings;
mod ordering;
mod reassignment;
mod recovery_page;
mod released_heads;
mod settlement;

const WITHIN: Duration = Duration::from_secs(10);
const INSERT: &str = "WITH ins AS ( \
    INSERT INTO loops.active_turns \
      (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, actor, kind, \
       status, request_json, created_at, updated_at) \
    VALUES ($1, $2, $2, $3, $4, $1, 'fixture-digest', 'fixture:steer', \
            $5, $7, '{\"prompt\":\"fixture\"}', $6, $6) \
    RETURNING thread_id, created_at \
) \
UPDATE loops.threads l \
SET ready_at = CASE WHEN l.active_run_id IS NULL \
                         AND l.active_connection_id IS NULL \
                         AND l.run_expires_at <= clock_timestamp() \
                    THEN COALESCE(l.ready_at, ins.created_at) \
                    ELSE l.ready_at END, \
    updated_at = now() \
FROM ins WHERE l.id = ins.thread_id";
const FINISH: &str = "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *), \
    archived AS (INSERT INTO loops.done_turns \
      (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
       producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
       resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
       settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
       durable_task_activity_sequence, opening_counted, created_at) \
    SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
           producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
           resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
           now(), durable_task_id, durable_task_generation, durable_task_activity, \
           durable_task_activity_sequence, (opened_at IS NOT NULL), created_at FROM moved) \
    UPDATE loops.threads l \
    SET ready_at = CASE WHEN l.active_run_id IS NULL \
                             AND l.active_connection_id IS NULL \
                             AND l.run_expires_at <= clock_timestamp() \
                        THEN (SELECT MIN(i.created_at) FROM loops.active_turns i \
                              WHERE i.thread_id = l.id AND i.id NOT IN (SELECT id FROM moved)) \
                        ELSE l.ready_at END, \
        updated_at = now() \
    WHERE l.id IN (SELECT DISTINCT thread_id FROM moved)";
const STAMPS: &str = "SELECT a.run_fence, s.fencing_token FROM loops.active_turns a \
    LEFT JOIN loops.threads s ON s.id = a.thread_id WHERE a.id = $1 \
    UNION ALL \
    SELECT a.run_fence, s.fencing_token FROM loops.done_turns a \
    LEFT JOIN loops.threads s ON s.id = a.thread_id WHERE a.id = $1";
const LOCK: &str = "SELECT id FROM loops.active_turns WHERE id = $1 FOR UPDATE";
/// The fence a fleet's thread holds before its first assignment.
const UNASSIGNED: Option<i64> = Some(0);

async fn enqueue(fixtures: &Fixtures, fleet: &Uuid7, workspace: &Uuid7) -> Uuid7 {
    let id = afd_db::test_util::mint_id();
    sqlx::query(INSERT)
        .bind(&id)
        .bind(fleet)
        .bind(workspace)
        .bind(afd_turns::Producer::Steer.as_str())
        .bind(af_wire::turn::TurnKind::Chat.as_str())
        .bind(fixtures.enrolled_at().to_sqlx())
        .bind(af_core::turn::status::QUEUED)
        .execute(
            &mut *fixtures
                .database
                .acquire()
                .await
                .expect("runtime connection"),
        )
        .await
        .expect("accepted fixture row");
    id
}

async fn stamps(fixtures: &Fixtures, event: &Uuid7) -> (Option<i64>, Option<i64>) {
    sqlx::query_as(STAMPS)
        .bind(event)
        .fetch_one(
            &mut *fixtures
                .database
                .acquire()
                .await
                .expect("runtime connection"),
        )
        .await
        .expect("queue and thread fences")
}

async fn next(runs: &Runs, runner: &Uuid7) -> Option<Acquired> {
    tokio::time::timeout(WITHIN, runs.select(runner, &[]))
        .await
        .expect("assignment never waits on the turn head")
        .expect("valid assignment")
}

#[tokio::test]
async fn test_fleet_rows_run_in_order() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, _, [runner]) = seeded_parts::<1>(&fixtures).await;
    let runs = fixtures.runs_with_dead_bus();
    let mut events = Vec::new();
    for _ in 0..3 {
        events.push(enqueue(&fixtures, &fleet, &workspace).await);
    }
    let head = events.first().expect("three turns");
    assert_eq!(stamps(&fixtures, head).await, (None, UNASSIGNED));
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("runtime connection");
    for event in events {
        let acquired = next(&runs, &runner).await.expect("the head in order");
        assert_eq!(acquired.turn_id, event);
        finish(&runs, &mut connection, acquired).await;
    }
    assert!(
        next(&runs, &runner).await.is_none(),
        "settled rows stay out"
    );
    drop(connection);
    drop(runs);
    fixtures.cleanup().await;
}

/// Advance the ordering fixture; the benchmark separately drives real reports.
async fn finish(runs: &Runs, connection: &mut sqlx::PgConnection, acquired: Acquired) {
    sqlx::query(FINISH)
        .bind(&acquired.turn_id)
        .execute(connection)
        .await
        .expect("fixture settled");
    runs.release(&acquired.fleet_id, acquired.fence)
        .await
        .expect("thread free");
}

#[tokio::test]
async fn test_locked_head_does_not_expose_the_next_row_or_keep_a_thread() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, _, [runner]) = seeded_parts::<1>(&fixtures).await;
    let head = enqueue(&fixtures, &fleet, &workspace).await;
    let _later = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("runtime connection");
    let mut transaction = connection.begin().await.expect("head lock transaction");
    sqlx::query(LOCK)
        .bind(&head)
        .fetch_one(&mut *transaction)
        .await
        .expect("head locked");
    assert!(next(&runs, &runner).await.is_none());
    assert_eq!(
        stamps(&fixtures, &head).await,
        (None, UNASSIGNED),
        "empty assignment rolls the thread back"
    );
    transaction.rollback().await.expect("unlock head");
    assert_eq!(
        next(&runs, &runner).await.expect("head available").turn_id,
        head
    );
    drop(connection);
    drop(runs);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn test_assignment_decode_fault_rolls_back_both_the_fence_and_the_turn() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, _, [runner]) = seeded_parts::<1>(&fixtures).await;
    let event = enqueue(&fixtures, &fleet, &workspace).await;
    // Postgres accepts this timestamp, while the application timestamp bridge
    // refuses it. Failure occurs after thread and turn updates in the query.
    let mut connection = fixtures
        .database
        .acquire()
        .await
        .expect("runtime connection");
    sqlx::query("UPDATE loops.active_turns SET created_at = 'infinity' WHERE id = $1")
        .bind(&event)
        .execute(&mut *connection)
        .await
        .expect("inject decode failure");
    let runs = fixtures.runs_with_dead_bus();
    let refused = runs
        .select(&runner, &[])
        .await
        .expect_err("invalid timestamp refuses assignment");
    assert!(
        refused.to_string().contains("turn ledger assignment"),
        "{refused}"
    );
    assert_eq!(stamps(&fixtures, &event).await, (None, UNASSIGNED));
    sqlx::query("UPDATE loops.active_turns SET created_at = $2 WHERE id = $1")
        .bind(&event)
        .bind(fixtures.enrolled_at().to_sqlx())
        .execute(&mut *connection)
        .await
        .expect("remove injected fault");
    let acquired = next(&runs, &runner)
        .await
        .expect("no leaked lock or thread");
    assert_eq!(acquired.fence.as_i64(), 1);
    assert_eq!(stamps(&fixtures, &event).await, (Some(1), Some(1)));
    drop(connection);
    drop(runs);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn a_locked_thread_is_skipped_without_changing_the_turn() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, _, [runner]) = seeded_parts::<1>(&fixtures).await;
    let event = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();
    let first = next(&runs, &runner).await.expect("first assignment");
    let mut connection = fixtures.database.acquire().await.expect("database");
    sqlx::query(
        "UPDATE loops.threads SET run_expires_at = now()-interval '1 second' WHERE fleet_id=$1",
    )
    .bind(&fleet)
    .execute(&mut *connection)
    .await
    .expect("expire thread");
    let mut lock = connection.begin().await.expect("lock transaction");
    sqlx::query("SELECT fleet_id FROM loops.threads WHERE fleet_id=$1 FOR UPDATE")
        .bind(&fleet)
        .execute(&mut *lock)
        .await
        .expect("hold thread");
    assert!(next(&runs, &runner).await.is_none());
    assert_eq!(
        stamps(&fixtures, &event).await.0,
        Some(first.fence.as_i64())
    );
    lock.rollback().await.expect("release thread");
    assert!(
        next(&runs, &runner)
            .await
            .expect("assignment after release")
            .fence
            > first.fence
    );
    drop(connection);
    fixtures.cleanup().await;
}
