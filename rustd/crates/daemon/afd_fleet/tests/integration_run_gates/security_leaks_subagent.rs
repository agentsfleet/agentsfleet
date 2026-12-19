//! Dedicated security-leak regression test: a non-MCP subagent (`research`,
//! `mcp_tools: false`) receives zero MCP credentials or MCP capabilities even
//! when the workspace holds an enabled MCP server and its secret.

use af_wire::subagent_verb::WorkspaceMode;
use afd_db::test_util::mint_id;
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::subagent::InvokeSubagent;
use afd_vault::Kind;
use serde_json::{Value, json};

use super::access::Live;
use super::{assign, drive};
use crate::support::Fixtures;

#[tokio::test]
async fn integration_non_mcp_subagent_receives_no_mcp_credentials_or_capabilities() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");
    let plane = fixtures.plane();
    let standing = plane
        .standing(&live.ready.runner, live.run_id(), fence)
        .await
        .expect("standing");
    let guard = WriteFence::new(live.ready.runner.clone(), live.run_id(), fence);

    fixtures
        .store_secret_kind(
            &live.workspace,
            "docs-mcp-secret",
            Kind::CustomSecret,
            &json!({"token": "mcp_only_never_in_research_subagent"}),
        )
        .await;
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO connector.mcp_servers
           (id, workspace_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, probe_status, resource_version, created_at, updated_at)
         VALUES ($1, $2, 'docs', 'Docs MCP', 'https://docs.example.test/mcp', 'bearer_secret', 'docs-mcp-secret', true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint_id())
    .bind(&live.workspace)
    .execute(&mut *conn)
    .await
    .expect("seed mcp server");
    sqlx::query("UPDATE runner.runners SET worker_count = 4 WHERE id = $1")
        .bind(&live.ready.runner)
        .execute(&mut *conn)
        .await
        .expect("allow concurrent subagent run on fixture runner");
    drop(conn);

    let spawned = fixtures
        .runs()
        .invoke_subagent(
            &standing,
            InvokeSubagent {
                type_name: "research",
                role: "Codebase Researcher",
                prompt: "Inspect repo",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            &guard,
            fixtures.enrolled_at(),
        )
        .await
        .expect("spawn research subagent");
    assert_eq!(spawned.role, "Codebase Researcher");

    let assigned = assign(&fixtures, &live.ready).await;
    let child_payload = drive(&fixtures, &live.ready, assigned)
        .await
        .expect("research subagent run delivered");
    let serialized = child_payload.to_string();
    assert!(
        !serialized.contains("mcp_only_never_in_research_subagent"),
        "non-MCP subagent must not receive MCP-only credentials"
    );
    assert!(
        !serialized.contains("docs-mcp-secret"),
        "non-MCP subagent must not receive MCP secret names"
    );
    let mcp_caps = child_payload
        .pointer("/workspace_capabilities/mcp_servers")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    assert_eq!(
        mcp_caps, 0,
        "non-MCP subagent must advertise no MCP servers"
    );

    fixtures.cleanup().await;
}
