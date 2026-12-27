//! Settled reports build the workspace scrubber once and reuse it for
//! post-commit memory ingestion, masking both workspace and organization MCP
//! secrets across committed answers and queued turn payloads.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{self, Ran, Window as Counted};
use afd_memory::{PgStore, backend::pg_text::PgTextBackend};
use afd_vault::Kind;
use serde_json::{Value, json};

use crate::report_seed::{Held, held_turn};
use crate::rows::Row;
use crate::seed::ACTOR;
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

const WS_SECRET_NAME: &str = "incident-ws-token";
const WS_SECRET_VALUE: &str = "ws-secret-value-019a";
const MCP_SECRET_NAME: &str = "incident-org-mcp";
const MCP_SECRET_VALUE: &str = "mcp-secret-value-019b";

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
            MCP_SECRET_NAME,
            Kind::McpToken,
            &json!({"token": MCP_SECRET_VALUE}),
        )
        .await;
    let mut conn = held.fixtures.database.acquire().await.expect("mcp conn");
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
}

async fn take_ingest_payload(held: &Held) -> Value {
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
    let raw: String = sqlx::query_scalar(
        "DELETE FROM memory.ingest_jobs WHERE fleet_id = $1 AND turn_id = $2 \
         RETURNING payload_json",
    )
    .bind(&held.fleet)
    .bind(&held.turn_id)
    .fetch_one(&mut *tx)
    .await
    .expect("settled turn enqueued for memory ingest");
    tx.commit().await.expect("finish queue read");
    serde_json::from_str(&raw).expect("ingest payload is json")
}

fn assert_single_scrubber_build(ran: &Ran) {
    let tenant_envelopes: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| sql.contains("vault.tenant_secrets") && sql.contains("dek_ciphertext"))
        .map(|(_, calls)| calls)
        .sum();
    assert_eq!(
        ran.calls_containing("FROM vault.secrets"),
        2,
        "workspace vault directory + envelope read must run once each per settled report: {:?}",
        ran.statements()
    );
    assert_eq!(
        tenant_envelopes,
        1,
        "tenant vault envelope read must run once per settled report: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("FROM app.mcp_servers"),
        1,
        "enabled org mcp server read must run once per settled report: {:?}",
        ran.statements()
    );
}

fn assert_masked_ingest_payload(payload: &Value) {
    for field in ["user_message", "assistant_message"] {
        let text = payload[field].as_str().expect("string turn field");
        assert!(!text.contains(WS_SECRET_VALUE), "{field} leaked ws secret");
        assert!(
            !text.contains(MCP_SECRET_VALUE),
            "{field} leaked org mcp secret"
        );
        assert!(
            text.contains(&format!("«secret:{WS_SECRET_NAME}.token»")),
            "{field} missing ws secret mask: {text}"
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
        "message": format!("Investigate outage with {WS_SECRET_VALUE} and {MCP_SECRET_VALUE}")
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
    request.response_text =
        format!("Resolved outage using {WS_SECRET_VALUE} and {MCP_SECRET_VALUE}").into();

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

    assert_single_scrubber_build(&ran);
    let answer = held
        .fixtures
        .text(Row::Event(&held.fleet, &held.turn_id), "answer_text")
        .await
        .expect("committed answer_text");
    assert!(answer.contains("Resolved outage using"));
    assert!(!answer.contains(WS_SECRET_VALUE));
    assert!(!answer.contains(MCP_SECRET_VALUE));
    assert_masked_ingest_payload(&take_ingest_payload(&held).await);

    owner.close().await;
    held.fixtures.cleanup().await;
}
