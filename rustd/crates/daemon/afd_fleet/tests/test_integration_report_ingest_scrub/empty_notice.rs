//! Lazy scrubbing and fail-closed proofs for empty reports carrying settlement notices.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{self, Window as Counted};
use afd_vault::{Kind, Vault};
use serde_json::{Value, json};

use super::{
    MCP_SECRET_NAME, MCP_SECRET_VALUE, WS_SECRET_NAME, WS_SECRET_VALUE,
    assert_single_folded_scrubber_build, plane_with_hybrid_memory, seed_scrubber_secrets,
    set_publish_grant, take_ingest_payload,
};
use crate::report_seed::{FIXTURE_KEK_HEX, Held, held_turn};
use crate::seed::ACTOR;
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

const NOTICE_SECRET_NAME: &str = "notice-marker-token";
const NOTICE_SECRET_VALUE: &str = "current state is preserved";

async fn insert_stale_task_thread_and_item(
    tx: &mut sqlx::PgConnection,
    held: &Held,
    task_id: &Uuid7,
    item_id: &Uuid7,
) {
    sqlx::query(
        "INSERT INTO loops.threads \
           (id, fleet_id, workspace_id, tenant_id, thread_type, status, fencing_token, \
            run_expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'task', 'active', 1, now() + interval '5 minutes', now(), now())",
    )
    .bind(task_id)
    .bind(&held.fleet)
    .bind(&held.acquired.workspace_id)
    .bind(&held.tenant)
    .execute(&mut *tx)
    .await
    .expect("insert task thread");
    sqlx::query(
        "INSERT INTO fleet.task_items \
           (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, \
            action, durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 0, 'digest', 'create', $6, now(), now())",
    )
    .bind(item_id)
    .bind(&held.fleet)
    .bind(&held.acquired.workspace_id)
    .bind(&held.turn_id)
    .bind(mint_id())
    .bind(task_id)
    .execute(&mut *tx)
    .await
    .expect("insert task item");
}

async fn insert_stale_task_and_attach(
    tx: &mut sqlx::PgConnection,
    held: &Held,
    task_id: &Uuid7,
    item_id: &Uuid7,
) {
    sqlx::query(
        "INSERT INTO fleet.tasks \
           (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, objective, \
            questions, goal_hash, target, status, resource_version, generation, stop_generation, \
            input_sequence, covered_input_sequence, commit_sequence, confirmed_commit_sequence, \
            used_model_nanos, used_running_nanos, used_runs, used_commits, used_decision_calls, \
            created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'Stale task', 'Verify notice scrub', '[]'::jsonb, 'hash', \
                 '{}'::jsonb, 'running', 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, now(), now())",
    )
    .bind(task_id)
    .bind(&held.fleet)
    .bind(&held.acquired.workspace_id)
    .bind(&held.tenant)
    .bind(item_id)
    .execute(&mut *tx)
    .await
    .expect("insert stale durable task");
    sqlx::query(
        "UPDATE loops.runs \
            SET durable_task_id = $2, durable_task_generation = 1, \
                durable_task_stop_generation = 0 \
          WHERE id = $1",
    )
    .bind(&held.issued.run_id)
    .bind(task_id)
    .execute(&mut *tx)
    .await
    .expect("attach durable task to active run");
    sqlx::query(
        "UPDATE loops.active_turns \
            SET durable_task_id = $2, durable_task_generation = 1 \
          WHERE id = $1",
    )
    .bind(&held.turn_id)
    .bind(task_id)
    .execute(&mut *tx)
    .await
    .expect("attach durable task to active turn");
}

/// Binds `held`'s active run to a stale durable task (`generation` moved) so
/// `commit_report` produces a non-empty settlement `notice` even when the runner
/// reports empty `response_text` and empty `failure_detail`.
async fn bind_stale_durable_task(held: &Held) {
    let task_id = mint_id();
    let item_id = mint_id();
    let mut conn = held.fixtures.database.acquire().await.expect("task conn");
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("task tx");
    insert_stale_task_thread_and_item(&mut tx, held, &task_id, &item_id).await;
    insert_stale_task_and_attach(&mut tx, held, &task_id, &item_id).await;
    tx.commit().await.expect("commit stale durable task");
}

fn assert_scrubbed_notice_payload(payload: &Value) {
    let user_message = payload
        .get("user_message")
        .and_then(Value::as_str)
        .expect("user_message");
    let assistant_message = payload
        .get("assistant_message")
        .and_then(Value::as_str)
        .expect("assistant_message");
    assert!(!user_message.contains(WS_SECRET_VALUE));
    assert!(!user_message.contains(MCP_SECRET_VALUE));
    assert!(user_message.contains(&format!("«secret:{WS_SECRET_NAME}.token»")));
    assert!(user_message.contains(&format!("«secret:{MCP_SECRET_NAME}.token»")));
    assert!(
        !assistant_message.contains(NOTICE_SECRET_VALUE),
        "notice text must also be scrubbed before ingest: {assistant_message}"
    );
    assert!(
        assistant_message.contains(&format!("«secret:{NOTICE_SECRET_NAME}.token»")),
        "notice text must contain mask token: {assistant_message}"
    );
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));
}

#[tokio::test]
async fn empty_report_with_notice_lazily_scrubs_both_prompt_and_notice() {
    let prompt_json = json!({
        "message": format!("Check incident with {WS_SECRET_VALUE} and {MCP_SECRET_VALUE}")
    })
    .to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    seed_scrubber_secrets(&held).await;
    held.fixtures
        .store_secret_kind(
            &held.acquired.workspace_id,
            NOTICE_SECRET_NAME,
            Kind::CustomSecret,
            &json!({"token": NOTICE_SECRET_VALUE, "host": "notice.fixture.test"}),
        )
        .await;
    set_publish_grant(&held, true).await;
    bind_stale_durable_task(&held).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let plane = plane_with_hybrid_memory(&held);
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "".into();
    request.failure_detail = "".into();

    let window = Counted::open(&owner).await;
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("stale durable task report settles with notice");
    let ran = window.close().await;

    assert_single_folded_scrubber_build(&ran);
    let payload = take_ingest_payload(&held)
        .await
        .expect("notice-bearing turn lazily scrubbed and enqueued");
    assert_scrubbed_notice_payload(&payload);

    owner.close().await;
    held.fixtures.cleanup().await;
}

#[tokio::test]
async fn empty_report_with_notice_fails_closed_when_lazy_scrubber_fails() {
    let prompt_json = json!({
        "message": format!("Do not leak {WS_SECRET_VALUE} when vault is down")
    })
    .to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    bind_stale_durable_task(&held).await;

    let kek = Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("fixture kek"));
    let mut plane = plane_with_hybrid_memory(&held);
    // Unreachable vault pool proves report_with skipped pre-commit scrubbing while
    // enqueue_memory_ingest failed closed when the lazy scrubber errored.
    plane.vault = Vault::new(afd_db::test_util::unreachable_db(), kek, Entropy::new());
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "".into();
    request.failure_detail = "".into();

    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("empty report commits even when vault is unavailable");

    assert!(
        take_ingest_payload(&held).await.is_none(),
        "fail-closed lazy scrubber must never enqueue unscrubbed text into memory.ingest_jobs"
    );

    held.fixtures.cleanup().await;
}
