//! Database seeding and lease-reap helpers for the unified lanes E2E failover test.
#![expect(
    clippy::expect_used,
    reason = "integration test helpers fail loudly on setup errors"
)]

use std::time::Duration;

use af_core::id::Uuid7;
use afd_db::test_util::mint_id;
use serde_json::json;

use crate::e2e::Scenario;

use super::child;

const REAP_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_STEP: Duration = Duration::from_millis(50);

pub(super) async fn seed_durable_task_lane(scene: &Scenario) -> (Uuid7, Uuid7) {
    let (durable_task_id, item_id, turn_id) = (mint_id(), mint_id(), mint_id());
    let mut conn = scene.booted.database.acquire().await.expect("db");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin tx");
    sqlx::query(
        "INSERT INTO fleet.durable_task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())",
    )
    .bind(&item_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.turn_id)
    .bind(&durable_task_id)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO exec.lanes \
         (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status, \
          fencing_token, run_expires_at, ready_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, $2, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now(), now())",
    )
    .bind(&durable_task_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.tenant)
    .execute(&mut *tx)
    .await
    .expect("seed task lane");
    sqlx::query(
        "INSERT INTO fleet.durable_tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, title, \
          objective, questions, goal_digest, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, effect_cursor, \
          confirmed_effect_watermark, max_model_nanos, used_model_nanos, max_running_nanos, \
          used_running_nanos, max_runs, used_runs, max_publications, used_publications, \
          max_decision_calls, used_decision_calls, expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'failover-task', 'verify task lane', '[]'::jsonb, \
                 repeat('b', 64), '{\"kind\":\"api_only\"}'::jsonb, 'ready', 1, 1, 0, 0, 0, 0, 0, \
                 100000000000, 0, 600000000000, 0, 10, 0, 10, 0, 10, 0, \
                 now() + interval '1 hour', now(), now())",
    )
    .bind(&durable_task_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.tenant)
    .bind(&item_id)
    .execute(&mut *tx)
    .await
    .expect("seed durable task");
    insert_task_inbox(&mut tx, scene, &durable_task_id, &turn_id).await;
    tx.commit().await.expect("commit durable task lane");
    afd_bus::wake::publish(&scene.booted.bus, scene.fleet.clone()).await;
    (durable_task_id, turn_id)
}

async fn insert_task_inbox(
    tx: &mut sqlx::PgConnection,
    scene: &Scenario,
    durable_task_id: &Uuid7,
    turn_id: &Uuid7,
) {
    let body = json!({
        "message": "verify task lane",
        "kind": "durable_task_continuation",
        "durable_task_id": durable_task_id,
        "generation": 1
    })
    .to_string();
    sqlx::query(
        "INSERT INTO exec.inbox \
         (id, lane_id, fleet_id, workspace_id, producer, producer_key, payload_digest, actor, \
          kind, status, request_json, durable_task_id, durable_task_generation, created_at, updated_at) \
         VALUES ($1, $7, $2, $3, $8, $4, repeat('c', 64), $5, 'chat', 'queued', $6::jsonb, $7, 1, now(), now())",
    )
    .bind(turn_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(format!("{durable_task_id}:1"))
    .bind(format!("durable_task:{durable_task_id}"))
    .bind(&body)
    .bind(durable_task_id)
    .bind(afd_turns::Producer::DurableTaskContinuation.as_str())
    .execute(tx)
    .await
    .expect("seed task inbox turn");
}

pub(super) async fn expire_and_wait_for_reap(scene: &Scenario, killed: &child::KilledRun) {
    let conn_id = Uuid7::parse(&killed.conn_id).expect("conn_id");
    let run_id = Uuid7::parse(&killed.run_id).expect("run_id");
    let mut db = scene.booted.database.acquire().await.expect("db");
    sqlx::query(
        "UPDATE runner.connections SET lease_expires_at = clock_timestamp() - interval '1 second' \
         WHERE id = $1",
    )
    .bind(&conn_id)
    .execute(&mut *db)
    .await
    .expect("expire runner 1 connection lease");
    sqlx::query(
        "UPDATE thread.timers SET fire_at = clock_timestamp() - interval '1 second' \
         WHERE timer_type = 'lease_reaper' AND fired_at IS NULL AND cancelled_at IS NULL",
    )
    .execute(&mut *db)
    .await
    .expect("advance lease_reaper timer");
    drop(db);
    scene
        .booted
        .bus
        .publish(&afd_bus::Subject::TimersWake, "")
        .await
        .expect("publish timers wake");
    tokio::time::timeout(REAP_TIMEOUT, async {
        loop {
            let reaped: (String, bool) = sqlx::query_as(
                "SELECT status, billed_at IS NOT NULL FROM exec.attempts WHERE id = $1",
            )
            .bind(&run_id)
            .fetch_one(&mut *scene.booted.database.acquire().await.expect("db"))
            .await
            .expect("poll reaped attempt 1");
            if reaped == ("expired".to_owned(), true) {
                return;
            }
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("TimerDispatcher bulk-reaps SIGKILLed runner 1 attempt");
}
