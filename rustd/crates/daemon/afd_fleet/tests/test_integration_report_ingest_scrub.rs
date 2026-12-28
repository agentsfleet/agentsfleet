//! Settled reports lazily build the workspace scrubber, fold its non-secret
//! metadata reads into one query, and project memory-ingest inputs directly
//! from `commit_report.sql`, masking workspace and organization MCP secrets
//! across committed answers and queued turn payloads.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{self, Ran, Window as Counted};
use afd_fleet::run::{Terminal, Verdict};
use afd_memory::{Memories, PgStore, backend::pg_text::PgTextBackend};
use afd_vault::{Kind, Vault};
use serde_json::{Value, json};

use crate::report_seed::{FIXTURE_KEK_HEX, Held, held_turn};
use crate::rows::Row;
use crate::seed::ACTOR;
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

const WS_SECRET_NAME: &str = "incident-ws-token";
const WS_SECRET_VALUE: &str = "ws-secret-value-019a";
const HOSTLESS_SECRET_NAME: &str = "incident-hostless-token";
const HOSTLESS_SECRET_VALUE: &str = "hostless-secret-019c";
const NOTICE_SECRET_NAME: &str = "notice-marker-token";
const NOTICE_SECRET_VALUE: &str = "current state is preserved";
const MCP_SECRET_NAME: &str = "incident-org-mcp";
const MCP_SECRET_VALUE: &str = "mcp-secret-value-019b";

const SELECT_ACCESS_SQL: &str = "memory_reads_workspace, memory_publishes_workspace";
const SOLO_VAULT_LIST_SQL: &str = "SELECT key_name, created_at, meta_kind";

async fn seed_scrubber_secrets(held: &Held) {
    let workspace = &held.acquired.workspace_id;
    held.fixtures
        .store_secret_kind(
            workspace,
            WS_SECRET_NAME,
            Kind::CustomSecret,
            &json!({"token": WS_SECRET_VALUE, "host": "api.fixture.test"}),
        )
        .await;
    held.fixtures
        .store_secret_kind(
            workspace,
            HOSTLESS_SECRET_NAME,
            Kind::CustomSecret,
            &json!({"token": HOSTLESS_SECRET_VALUE, "host": "hostless.fixture.test"}),
        )
        .await;
    let mut conn = held.fixtures.database.acquire().await.expect("mcp conn");
    sqlx::query(
        "UPDATE vault.secrets SET meta_host = NULL WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(workspace)
    .bind(HOSTLESS_SECRET_NAME)
    .execute(&mut *conn)
    .await
    .expect("clear meta_host to prove scrubber ignores meta_host");
    held.fixtures
        .store_secret_kind(
            workspace,
            MCP_SECRET_NAME,
            Kind::McpToken,
            &json!({"token": MCP_SECRET_VALUE}),
        )
        .await;
    sqlx::query(
        "INSERT INTO app.mcp_servers \
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, \
            probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'incident-mcp', 'Incident MCP', 'https://mcp.fixture.test/mcp', \
                 'bearer_secret', $3, true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint_id())
    .bind(&held.tenant)
    .bind(MCP_SECRET_NAME)
    .execute(&mut *conn)
    .await
    .expect("seed enabled organization mcp server");
    // Restricting a custom secret on the fleet must not exempt it from output scrubbing.
    sqlx::query(
        "INSERT INTO fleet.access_restrictions \
           (id, fleet_id, resource_namespace, resource_name, created_at) \
         VALUES ($1, $2, 'vault', $3, now())",
    )
    .bind(mint_id())
    .bind(&held.fleet)
    .bind(WS_SECRET_NAME)
    .execute(&mut *conn)
    .await
    .expect("seed fleet vault restriction");
}

async fn set_publish_grant(held: &Held, publishes: bool) {
    let mut conn = held.fixtures.database.acquire().await.expect("grant conn");
    sqlx::query("UPDATE fleet.fleets SET memory_publishes_workspace = $2 WHERE id = $1")
        .bind(&held.fleet)
        .bind(publishes)
        .execute(&mut *conn)
        .await
        .expect("update memory_publishes_workspace");
}

/// Binds `held`'s active run to a stale durable task (`generation` moved) so
/// `commit_report` produces a non-empty settlement `notice` even when the runner
/// reports empty `response_text` and empty `failure_detail`.
async fn bind_stale_durable_task(held: &Held) {
    let task_id = mint_id();
    let item_id = mint_id();
    let binding_key = mint_id();
    let mut conn = held.fixtures.database.acquire().await.expect("task conn");
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("task tx");
    sqlx::query(
        "INSERT INTO loops.threads \
           (id, fleet_id, workspace_id, tenant_id, thread_type, status, fencing_token, \
            run_expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'task', 'active', 1, now() + interval '5 minutes', now(), now())",
    )
    .bind(&task_id)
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
    .bind(&item_id)
    .bind(&held.fleet)
    .bind(&held.acquired.workspace_id)
    .bind(&held.turn_id)
    .bind(&binding_key)
    .bind(&task_id)
    .execute(&mut *tx)
    .await
    .expect("insert task item");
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
    .bind(&task_id)
    .bind(&held.fleet)
    .bind(&held.acquired.workspace_id)
    .bind(&held.tenant)
    .bind(&item_id)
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
    .bind(&task_id)
    .execute(&mut *tx)
    .await
    .expect("attach durable task to active run");
    sqlx::query(
        "UPDATE loops.active_turns \
            SET durable_task_id = $2, durable_task_generation = 1 \
          WHERE id = $1",
    )
    .bind(&held.turn_id)
    .bind(&task_id)
    .execute(&mut *tx)
    .await
    .expect("attach durable task to active turn");
    tx.commit().await.expect("commit stale durable task");
}

async fn take_ingest_payload(held: &Held) -> Option<Value> {
    let mut conn = held
        .fixtures
        .database
        .acquire()
        .await
        .expect("queue connection");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("queue read transaction");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("memory role");
    let raw: Option<String> = sqlx::query_scalar(
        "DELETE FROM memory.ingest_jobs WHERE fleet_id = $1 AND turn_id = $2 \
         RETURNING payload_json",
    )
    .bind(&held.fleet)
    .bind(&held.turn_id)
    .fetch_optional(&mut *tx)
    .await
    .expect("read memory ingest job");
    tx.commit().await.expect("finish queue read");
    raw.map(|body| serde_json::from_str(&body).expect("ingest payload is json"))
}

fn folded_scrubber_metadata_calls(ran: &Ran) -> u64 {
    ran.statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("FROM vault.secrets")
                && sql.contains("FROM app.mcp_servers")
                && !sql.contains("fleet.access_restrictions")
        })
        .map(|(_, calls)| *calls)
        .sum()
}

fn solo_mcp_list_calls(ran: &Ran) -> u64 {
    ran.statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("FROM app.mcp_servers") && !sql.contains("FROM vault.secrets")
        })
        .map(|(_, calls)| *calls)
        .sum()
}

fn assert_no_ingest_input_queries(ran: &Ran) {
    let standalone_turn_request: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("SELECT request_json::text") && !sql.contains("WITH scope AS MATERIALIZED")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        standalone_turn_request,
        0,
        "turn request_json must be projected from commit_report, not re-read: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing(SELECT_ACCESS_SQL),
        0,
        "memory_publishes_workspace must be projected from commit_report, not re-read: {:?}",
        ran.statements()
    );
}

fn assert_single_folded_scrubber_build(ran: &Ran) {
    let ws_envelopes: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| sql.contains("vault.secrets") && sql.contains("dek_ciphertext"))
        .map(|(_, calls)| *calls)
        .sum();
    let tenant_envelopes: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| sql.contains("vault.tenant_secrets") && sql.contains("dek_ciphertext"))
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(
        folded_scrubber_metadata_calls(ran),
        1,
        "folded scrubber_metadata query must run once per settled report: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing(SOLO_VAULT_LIST_SQL),
        0,
        "unfolded workspace vault directory list must not run on shared pool: {:?}",
        ran.statements()
    );
    assert_eq!(
        solo_mcp_list_calls(ran),
        0,
        "unfolded mcp server list must not run on shared pool: {:?}",
        ran.statements()
    );
    assert_eq!(
        ws_envelopes,
        1,
        "workspace vault envelope read must run once per settled report: {:?}",
        ran.statements()
    );
    assert_eq!(
        tenant_envelopes,
        1,
        "tenant vault envelope read must run once per settled report: {:?}",
        ran.statements()
    );
    assert_no_ingest_input_queries(ran);
}

fn assert_masked_ingest_payload(payload: &Value) {
    for field in ["user_message", "assistant_message"] {
        let text = payload
            .get(field)
            .and_then(Value::as_str)
            .expect("string turn field");
        assert!(!text.contains(WS_SECRET_VALUE), "{field} leaked ws secret");
        assert!(
            !text.contains(HOSTLESS_SECRET_VALUE),
            "{field} leaked hostless ws secret"
        );
        assert!(
            !text.contains(MCP_SECRET_VALUE),
            "{field} leaked org mcp secret"
        );
        assert!(
            text.contains(&format!("«secret:{WS_SECRET_NAME}.token»")),
            "{field} missing ws secret mask: {text}"
        );
        assert!(
            text.contains(&format!("«secret:{HOSTLESS_SECRET_NAME}.token»")),
            "{field} missing hostless ws secret mask: {text}"
        );
        assert!(
            text.contains(&format!("«secret:{MCP_SECRET_NAME}.token»")),
            "{field} missing mcp secret mask: {text}"
        );
    }
}

#[tokio::test]
async fn settled_report_reuses_workspace_scrubber_for_memory_ingest() {
    let prompt_json = json!({
        "message": format!(
            "Investigate outage with {WS_SECRET_VALUE}, {HOSTLESS_SECRET_VALUE}, and {MCP_SECRET_VALUE}"
        )
    })
    .to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    seed_scrubber_secrets(&held).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = format!(
        "Resolved outage using {WS_SECRET_VALUE}, {HOSTLESS_SECRET_VALUE}, and {MCP_SECRET_VALUE}"
    )
    .into();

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
        .expect("the report settles");
    let ran = window.close().await;

    assert_single_folded_scrubber_build(&ran);
    assert_eq!(
        ran.total(),
        9,
        "folded scrubber + projected ingest inputs drop report_with with secrets from 12 -> 9 SQL: {:?}",
        ran.statements()
    );
    let answer = held
        .fixtures
        .text(Row::Event(&held.fleet, &held.turn_id), "answer_text")
        .await
        .expect("committed answer_text");
    assert!(answer.contains("Resolved outage using"));
    assert!(!answer.contains(WS_SECRET_VALUE));
    assert!(!answer.contains(HOSTLESS_SECRET_VALUE));
    assert!(!answer.contains(MCP_SECRET_VALUE));
    let payload = take_ingest_payload(&held)
        .await
        .expect("settled turn enqueued for memory ingest");
    assert_masked_ingest_payload(&payload);
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(false));

    owner.close().await;
    held.fixtures.cleanup().await;
}

#[tokio::test]
async fn zero_secret_processed_report_folds_scrubber_and_projects_ingest_inputs() {
    let prompt_json = json!({ "message": "Summarize deployment status" }).to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    set_publish_grant(&held, true).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    let kept = held
        .runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await
        .expect("load run")
        .expect("active run");
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "All services healthy.".into();

    let acquires_before = held.fixtures.database.acquires();
    let window = Counted::open(&owner).await;
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            Some(kept),
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("report settles");
    let ran = window.close().await;
    let acquires = held.fixtures.database.acquires() - acquires_before;

    assert_eq!(
        folded_scrubber_metadata_calls(&ran),
        1,
        "zero-secret workspace must run 1 folded scrubber query (down from 2): {:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing(SOLO_VAULT_LIST_SQL), 0);
    assert_eq!(solo_mcp_list_calls(&ran), 0);
    assert_no_ingest_input_queries(&ran);
    assert_eq!(
        ran.total(),
        6,
        "zero-secret processed report with hybrid memory drops 9 -> 6 SQL: {:?}",
        ran.statements()
    );
    assert_eq!(
        acquires, 4,
        "zero-secret processed report with hybrid memory drops 7 -> 4 pool acquires"
    );

    let payload = take_ingest_payload(&held)
        .await
        .expect("enqueued memory ingest payload");
    assert_eq!(
        payload.get("user_message").and_then(Value::as_str),
        Some("Summarize deployment status")
    );
    assert_eq!(
        payload.get("assistant_message").and_then(Value::as_str),
        Some("All services healthy.")
    );
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));

    owner.close().await;
    held.fixtures.cleanup().await;
}

#[tokio::test]
async fn empty_report_without_notice_runs_zero_scrubber_queries() {
    let prompt_json = json!({ "message": "Run background check" }).to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let plane = held.fixtures.plane();
    let kept = held
        .runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await
        .expect("load run")
        .expect("active run");
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "".into();
    request.failure_detail = "".into();

    let acquires_before = held.fixtures.database.acquires();
    let window = Counted::open(&owner).await;
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            Some(kept),
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("empty report settles");
    let ran = window.close().await;
    let acquires = held.fixtures.database.acquires() - acquires_before;

    assert_eq!(
        folded_scrubber_metadata_calls(&ran),
        0,
        "empty report without notice must run 0 scrubber queries: {:?}",
        ran.statements()
    );
    assert_eq!(ran.calls_containing("FROM vault.secrets"), 0);
    assert_eq!(ran.calls_containing("FROM app.mcp_servers"), 0);
    assert_eq!(
        ran.total(),
        2,
        "empty report drops 4 -> 2 SQL (price read + commit_report): {:?}",
        ran.statements()
    );
    assert_eq!(
        acquires, 2,
        "empty report drops 4 -> 2 pool acquires (zero scrubber checkouts)"
    );

    owner.close().await;
    held.fixtures.cleanup().await;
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

    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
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
    let mut plane = held.fixtures.plane();
    // Unreachable vault pool proves two invariants in one run:
    // 1. report_with skipped workspace_scrubber before commit (commit succeeds).
    // 2. enqueue_memory_ingest failed closed when lazy scrubber errored (0 queued jobs).
    plane.vault = Vault::new(afd_db::test_util::unreachable_db(), kek, Entropy::new());
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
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

#[tokio::test]
async fn already_closed_active_turn_still_projects_request_json_and_publish_grant() {
    let prompt_json = json!({ "message": "Already ended active turn prompt" }).to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    set_publish_grant(&held, true).await;
    held.fixtures
        .end_event(&held.fleet, &held.turn_id, af_core::turn::status::PROCESSED)
        .await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "Late runner answer".into();

    let window = Counted::open(&owner).await;
    let reconciled = plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("already-closed turn settles");
    let ran = window.close().await;

    assert!(
        reconciled.completed_at.is_none(),
        "already-closed turn has closed=None"
    );
    assert_no_ingest_input_queries(&ran);
    let payload = take_ingest_payload(&held)
        .await
        .expect("already-closed turn still enqueues memory ingest");
    assert_eq!(
        payload.get("user_message").and_then(Value::as_str),
        Some("Already ended active turn prompt")
    );
    assert_eq!(
        payload.get("assistant_message").and_then(Value::as_str),
        Some("Late runner answer")
    );
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));

    owner.close().await;
    held.fixtures.cleanup().await;
}

#[tokio::test]
async fn already_archived_done_turn_still_projects_request_json_and_publish_grant() {
    let prompt_json = json!({ "message": "Already archived interpreted prompt" }).to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    set_publish_grant(&held, true).await;
    archive_interpreted_turn(&held).await;

    let owner = held.fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;

    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = "Settled after archival".into();

    let window = Counted::open(&owner).await;
    let reconciled = plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("already-archived turn settles");
    let ran = window.close().await;

    assert!(reconciled.completed_at.is_none());
    assert_no_ingest_input_queries(&ran);
    let payload = take_ingest_payload(&held)
        .await
        .expect("already-archived turn still enqueues memory ingest");
    assert_eq!(
        payload.get("user_message").and_then(Value::as_str),
        Some("Already archived interpreted prompt")
    );
    assert_eq!(
        payload.get("assistant_message").and_then(Value::as_str),
        Some("Settled after archival")
    );
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));

    owner.close().await;
    held.fixtures.cleanup().await;
}

async fn archive_interpreted_turn(held: &Held) {
    let mut db = held.fixtures.database.acquire().await.expect("db");
    sqlx::query("UPDATE loops.active_turns SET interpreted_at = now() WHERE id = $1")
        .bind(&held.turn_id)
        .execute(&mut *db)
        .await
        .expect("mark interpreted");
    let archived = held
        .runs
        .mark_terminal(
            &mut db,
            &held.fleet,
            &held.turn_id,
            Terminal {
                verdict: Verdict::Succeeded,
                response_text: "Task answered earlier",
                tokens: 0,
                wall_ms: 0,
                tool_calls: None,
            },
        )
        .await
        .expect("archive interpreted turn");
    assert!(archived.is_some());
}

#[tokio::test]
async fn distinct_vault_and_memory_pools_fall_back_with_exact_parity() {
    let prompt_json = json!({
        "message": format!(
            "Fallback scrub with {WS_SECRET_VALUE}, {HOSTLESS_SECRET_VALUE}, and {MCP_SECRET_VALUE}"
        )
    })
    .to_string();
    let held = held_turn(Fixtures::create_isolated().await, ACTOR, &prompt_json).await;
    seed_scrubber_secrets(&held).await;
    set_publish_grant(&held, true).await;

    let vault_db = held.fixtures.open(DbRole::Api).await;
    let memory_db = held.fixtures.open(DbRole::Api).await;
    let kek = Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("fixture kek"));

    let mut plane = held.fixtures.plane();
    plane.vault = Vault::new(vault_db.clone(), kek, Entropy::new());
    let postgres = PgStore::new(memory_db.clone(), Entropy::new());
    plane.memories = Memories::new(memory_db.clone(), Entropy::new()).with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    assert!(!plane.vault.uses_pool(&held.fixtures.database));
    assert!(!plane.memories.uses_pool(&held.fixtures.database));

    let mut request = report(&held, held.fence.as_u64(), Vec::new());
    request.response_text = format!(
        "Fallback answer with {WS_SECRET_VALUE}, {HOSTLESS_SECRET_VALUE}, and {MCP_SECRET_VALUE}"
    )
    .into();

    let vault_acquires_before = vault_db.acquires();
    let memory_acquires_before = memory_db.acquires();
    plane
        .report_with(
            &held.runner,
            &request,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("distinct-pool report settles");
    let vault_acquires = vault_db.acquires() - vault_acquires_before;
    let memory_acquires = memory_db.acquires() - memory_acquires_before;

    assert!(
        vault_acquires >= 1,
        "distinct vault pool must serve fallback directory + envelope reads (acquires={vault_acquires})"
    );
    assert!(
        memory_acquires >= 2,
        "distinct memory pool must serve publish_grant + enqueue_turn (acquires={memory_acquires})"
    );
    let payload = take_ingest_payload(&held)
        .await
        .expect("distinct-pool turn enqueued");
    assert_masked_ingest_payload(&payload);
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));

    vault_db.close().await;
    memory_db.close().await;
    held.fixtures.cleanup().await;
}
