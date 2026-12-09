//! Database seeding helpers for the packed CAS end-to-end suite.
#![expect(
    clippy::expect_used,
    reason = "test fixture: database seeding failures must abort the test loudly"
)]

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, SandboxTier};
use afd_db::test_util::{WorkspaceSeed, mint_id};
use serde_json::json;

use super::s3_server::{ACCESS_KEY, CREDENTIAL_NAME, SECRET_KEY};
use crate::e2e::Scenario;
use crate::e2e_seed::scenario_enrolment;

/// Seeds the platform admin workspace and its encrypted S3 access-pair secret.
pub(super) async fn seed_s3_custody(scene: &Scenario, admin: &Uuid7) {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    WorkspaceSeed::new(admin, &scene.tenant)
        .name("platform-packed-cas-e2e")
        .at(scene.seeded_at)
        .insert(&mut *conn)
        .await
        .expect("admin workspace seed");
    drop(conn);
    let pair = json!({
        "access_key_id": ACCESS_KEY,
        "secret_access_key": SECRET_KEY,
    })
    .to_string();
    crate::definition_install::seal(
        &scene.booted,
        admin,
        CREDENTIAL_NAME,
        &pair,
        scene.seeded_at,
    )
    .await;
}

/// Reads the workspace's numeric GitHub App installation identifier.
pub(super) async fn installation_id(scene: &Scenario) -> u64 {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let raw: String = sqlx::query_scalar(
        "SELECT external_account_id FROM connector.installs \
          WHERE workspace_id = $1 AND provider = $2",
    )
    .bind(&scene.workspace)
    .bind(afd_connector::Provider::GitHub.id())
    .fetch_one(&mut *conn)
    .await
    .expect("workspace GitHub installation");
    raw.parse().expect("numeric GitHub installation id")
}

/// Moves the fixture's initial chat turn out of `exec.inbox` so the seeded
/// durable task claims immediately.
pub(super) async fn settle_initial_turn(scene: &Scenario) {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    sqlx::query(
        "WITH moved AS (DELETE FROM exec.inbox WHERE id = $1 RETURNING *) \
         INSERT INTO exec.messages \
           (id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, lane_id, fleet_id, workspace_id, kind, actor, 'processed', \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                now(), interpreted_at, now(), durable_task_id, durable_task_generation, \
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL), \
                created_at FROM moved",
    )
    .bind(&scene.turn_id)
    .execute(&mut *conn)
    .await
    .expect("settle initial turn");
}

/// Grants `runner_id` durable-task support and `workers` concurrent worker slots.
pub(super) async fn configure_runner(scene: &Scenario, runner_id: &Uuid7, workers: u32) {
    let policy = AssignedPolicy {
        durable_tasks_enabled: true,
        decision_model_id: None,
        sandbox_tier: SandboxTier::Firecracker,
        network_policy: NetworkPolicy::AllowAll,
        registry_allowlist: Vec::new(),
        worker_count: workers,
    };
    afd_runner::Runners::new(scene.booted.database.clone(), Entropy::new())
        .platform()
        .edit(
            runner_id,
            afd_runner::RunnerEdit {
                assigned_policy: Some(&policy),
                labels: None,
            },
            af_core::clock::now(),
        )
        .await
        .expect("configure runner policy");
}

/// Registers a second runner carrying this scenario's fleet tag.
pub(super) async fn register_replacement_runner(scene: &Scenario) -> (Uuid7, String) {
    let mut request = scenario_enrolment(&scene.fleet);
    request.assigned_policy.durable_tasks_enabled = true;
    request.assigned_policy.network_policy = NetworkPolicy::AllowAll;
    request.assigned_policy.registry_allowlist.clear();
    request.assigned_policy.worker_count = 2;
    let enrolled = afd_runner::Runners::new(scene.booted.database.clone(), Entropy::new())
        .register(&request, "packed-cas-replacement", af_core::clock::now())
        .await
        .expect("replacement runner registers");
    (enrolled.runner_id, enrolled.token.expose().to_owned())
}

/// Seeds a ready durable task bound to `target` and wakes the fleet.
pub(super) async fn seed_ready_task_on(scene: &Scenario, title: &str, target: &str) -> Uuid7 {
    let (durable_task_id, item_id, turn_id) = (mint_id(), mint_id(), mint_id());
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin tx");
    insert_task_rows(&mut tx, scene, &durable_task_id, &item_id, (title, target)).await;
    insert_continuation(&mut tx, scene, &turn_id, &durable_task_id, title).await;
    tx.commit().await.expect("commit seeded task");
    afd_bus::wake::publish(&scene.booted.bus, scene.fleet.clone()).await;
    durable_task_id
}

async fn insert_task_rows(
    tx: &mut sqlx::PgConnection,
    scene: &Scenario,
    durable_task_id: &Uuid7,
    item_id: &Uuid7,
    (title, target): (&str, &str),
) {
    sqlx::query(
        "INSERT INTO fleet.durable_task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())",
    )
    .bind(item_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.turn_id)
    .bind(durable_task_id)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO exec.lanes \
         (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status, \
          fencing_token, run_expires_at, ready_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, $2, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(durable_task_id)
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
          confirmed_effect_watermark, used_model_nanos, max_running_nanos, \
          used_running_nanos, max_runs, used_runs, max_publications, used_publications, \
          max_decision_calls, used_decision_calls, expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'run packed cas task', '[]'::jsonb, repeat('b', 64), \
                 $7::jsonb, 'ready', 1, 1, 0, 0, 0, 0, 0, \
                 0, 600000000000, 0, 10, 0, 10, 0, 10, 0, \
                 now() + interval '1 hour', now(), now())",
    )
    .bind(durable_task_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.tenant)
    .bind(item_id)
    .bind(title)
    .bind(target)
    .execute(&mut *tx)
    .await
    .expect("seed durable task");
}

async fn insert_continuation(
    tx: &mut sqlx::PgConnection,
    scene: &Scenario,
    turn_id: &Uuid7,
    durable_task_id: &Uuid7,
    title: &str,
) {
    let key = format!("{durable_task_id}:1");
    let body = json!({
        "message": format!("work on {title}"),
        "kind": "durable_task_continuation",
        "durable_task_id": durable_task_id,
        "generation": 1,
    })
    .to_string();
    let actor = Cow::<str>::Owned(format!("durable_task:{durable_task_id}"));
    sqlx::query(
        "INSERT INTO exec.inbox \
         (id, lane_id, fleet_id, workspace_id, producer, producer_key, payload_digest, actor, kind, \
          status, request_json, durable_task_id, durable_task_generation, created_at, updated_at) \
         VALUES ($1, $7, $2, $3, $8, $4, repeat('c', 64), $5, 'chat', \
                 'queued', $6::jsonb, $7, 1, now(), now())",
    )
    .bind(turn_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&key)
    .bind(actor.as_ref())
    .bind(&body)
    .bind(durable_task_id)
    .bind(afd_turns::Producer::DurableTaskContinuation.as_str())
    .execute(&mut *tx)
    .await
    .expect("seed continuation turn");
}
