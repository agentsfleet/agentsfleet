//! Deterministic turns-ledger fixtures: queued `thread.turns` rows.
//!
//! Shared-database tests scope rows by fleet. Tests asserting deployment-wide
//! candidate or backlog counts use a private database.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;

/// Place a durable turn with the fixture's deterministic event clock.
pub(crate) async fn enqueue(
    database: &afd_db::Db,
    fleet: &Uuid7,
    workspace: &Uuid7,
    actor: &str,
    event_type: &str,
    request_json: &str,
    created_at: jiff::Timestamp,
) -> Uuid7 {
    use jiff_sqlx::ToSqlx as _;
    let event = afd_db::test_util::mint_id();
    sqlx::query(
        "WITH ins AS ( \
             INSERT INTO loops.active_turns \
               (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, \
                actor, kind, status, request_json, created_at, updated_at) \
             VALUES ($1, $2, $2, $3, 'steer', $1, 'fixture', $4, $5, $8, $6::jsonb, $7, $7) \
             RETURNING thread_id, created_at \
         ) \
         UPDATE loops.threads l \
         SET ready_at = CASE WHEN l.active_run_id IS NULL \
                                  AND l.active_connection_id IS NULL \
                                  AND l.run_expires_at <= clock_timestamp() \
                             THEN COALESCE(l.ready_at, ins.created_at) \
                             ELSE l.ready_at END, \
             updated_at = now() \
         FROM ins \
         WHERE l.id = ins.thread_id",
    )
    .bind(&event)
    .bind(fleet)
    .bind(workspace)
    .bind(actor)
    .bind(event_type)
    .bind(request_json)
    .bind(created_at.to_sqlx())
    .bind(af_core::turn::status::QUEUED)
    .execute(&mut *database.acquire().await.expect("runtime connection"))
    .await
    .expect("durable turn");
    event
}
