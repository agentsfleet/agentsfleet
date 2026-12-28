//! Projection proofs for already-closed/archived turns and distinct vault/memory pools.

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window as Counted};
use afd_fleet::run::{RunService, Terminal, Verdict};
use afd_memory::{Memories, PgStore, backend::pg_text::PgTextBackend};
use afd_vault::Vault;
use serde_json::{Value, json};

use super::{
    HOSTLESS_SECRET_VALUE, MCP_SECRET_VALUE, WS_SECRET_VALUE, assert_masked_ingest_payload,
    assert_no_ingest_input_queries, plane_with_hybrid_memory, seed_scrubber_secrets,
    set_publish_grant, take_ingest_payload,
};
use crate::report_seed::{FIXTURE_KEK_HEX, Held, held_turn};
use crate::seed::ACTOR;
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

fn assert_unmasked_shared_payload(payload: &Value, expected_user: &str, expected_assistant: &str) {
    assert_eq!(
        payload.get("user_message").and_then(Value::as_str),
        Some(expected_user)
    );
    assert_eq!(
        payload.get("assistant_message").and_then(Value::as_str),
        Some(expected_assistant)
    );
    assert_eq!(payload.get("shared").and_then(Value::as_bool), Some(true));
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

    let plane = plane_with_hybrid_memory(&held);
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
    assert_unmasked_shared_payload(
        &payload,
        "Already ended active turn prompt",
        "Late runner answer",
    );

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

    let plane = plane_with_hybrid_memory(&held);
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
    assert_unmasked_shared_payload(
        &payload,
        "Already archived interpreted prompt",
        "Settled after archival",
    );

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

fn plane_with_distinct_pools(
    held: &Held,
    vault_db: &afd_db::Db,
    memory_db: &afd_db::Db,
) -> RunService {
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
    plane
}

fn assert_distinct_pool_acquires(vault_acquires: u64, memory_acquires: u64) {
    assert!(
        vault_acquires >= 1,
        "distinct vault pool must serve fallback directory + envelope reads (acquires={vault_acquires})"
    );
    assert!(
        memory_acquires >= 2,
        "distinct memory pool must serve publish_grant + enqueue_turn (acquires={memory_acquires})"
    );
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
    let plane = plane_with_distinct_pools(&held, &vault_db, &memory_db);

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
    assert_distinct_pool_acquires(
        vault_db.acquires() - vault_acquires_before,
        memory_db.acquires() - memory_acquires_before,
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
