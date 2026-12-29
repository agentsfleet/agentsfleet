//! Settled reports lazily build the workspace scrubber, fold its non-secret
//! metadata reads into one query, and project memory-ingest inputs directly
//! from `commit_report.sql`, masking workspace and organization MCP secrets
//! across committed answers and queued turn payloads.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

#[path = "test_integration_report_ingest_scrub/closed_and_pools.rs"]
mod closed_and_pools;
#[path = "test_integration_report_ingest_scrub/empty_notice.rs"]
mod empty_notice;
#[path = "test_integration_report_ingest_scrub/settled.rs"]
mod settled;

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::Ran;
use afd_fleet::run::RunService;
use afd_memory::{PgStore, backend::pg_text::PgTextBackend};
use afd_vault::Kind;
use serde_json::{Value, json};

use crate::report_seed::Held;

const WS_SECRET_NAME: &str = "incident-ws-token";
const WS_SECRET_VALUE: &str = "ws-secret-value-019a";
const HOSTLESS_SECRET_NAME: &str = "incident-hostless-token";
const HOSTLESS_SECRET_VALUE: &str = "hostless-secret-019c";
const MCP_SECRET_NAME: &str = "incident-org-mcp";
const MCP_SECRET_VALUE: &str = "mcp-secret-value-019b";

const SELECT_ACCESS_SQL: &str = "memory_reads_workspace, memory_publishes_workspace";
const SOLO_VAULT_LIST_SQL: &str = "SELECT key_name, created_at, meta_kind";

fn plane_with_hybrid_memory(held: &Held) -> RunService {
    let mut plane = held.fixtures.plane();
    let postgres = PgStore::new(held.fixtures.database.clone(), Entropy::new());
    plane.memories = plane.memories.with_backend(
        Arc::new(PgTextBackend::new(postgres)),
        Duration::from_secs(1),
    );
    plane
}

async fn seed_org_mcp_and_restriction(conn: &mut sqlx::PgConnection, held: &Held) {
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
    seed_org_mcp_and_restriction(&mut conn, held).await;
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
