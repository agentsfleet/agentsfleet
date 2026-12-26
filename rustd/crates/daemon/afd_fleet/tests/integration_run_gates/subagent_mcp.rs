//! A subagent is offered the workspace's enabled MCP servers, as the fleet
//! that started it is.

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
async fn integration_a_subagent_is_offered_the_workspaces_mcp_servers() {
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

    let mcp_id = mint_id();
    let token_key = afd_vault::tenant::mcp_token_key(&mcp_id);
    fixtures
        .store_secret_kind(
            &live.workspace,
            &token_key,
            Kind::McpToken,
            &json!({"token": "docs-mcp-token-fixture"}),
        )
        .await;
    let tenant = fixtures.tenant_of(&live.workspace).await;
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO connector.mcp_servers
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, probe_status, resource_version, created_at, updated_at)
         VALUES ($1, $2, 'docs', 'Docs MCP', 'https://docs.example.test/mcp', 'bearer_secret', $3, true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(&mcp_id)
    .bind(&tenant)
    .bind(&token_key)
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
                type_name: None,
                role: "Codebase Researcher",
                prompt: "Inspect repo",
                model: None,
                workspace: WorkspaceMode::Inherit,
            },
            &guard,
            fixtures.enrolled_at(),
        )
        .await
        .expect("spawn subagent");
    assert_eq!(spawned.role, "Codebase Researcher");

    let assigned = assign(&fixtures, &live.ready).await;
    let child_payload = drive(&fixtures, &live.ready, assigned)
        .await
        .expect("subagent run delivered");
    let servers: Vec<&str> = child_payload
        .pointer("/workspace_capabilities/mcp_servers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|server| server.get("slug").and_then(Value::as_str))
        .collect();
    assert_eq!(servers, ["docs"]);

    // Verify `mint_scope` propagates `read_only = true` for the `inherit` child
    // and keeps `read_only = false` for the root fleet run.
    let parent_scope = fixtures
        .runs()
        .mint_scope(&live.ready.runner, &live.run_id(), fence)
        .await
        .expect("parent mint scope")
        .expect("parent scope present");
    assert!(!parent_scope.read_only);
    let child_run_id = af_core::id::Uuid7::parse(
        child_payload
            .get("run_id")
            .and_then(Value::as_str)
            .expect("child run_id"),
    )
    .expect("child run_id uuid");
    let child_fence = child_payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("child fence");
    let child_scope = fixtures
        .runs()
        .mint_scope(&live.ready.runner, &child_run_id, child_fence)
        .await
        .expect("child mint scope")
        .expect("child scope present");
    assert!(
        child_scope.read_only,
        "inherit subagent must be read_only at credential mint"
    );

    fixtures.cleanup().await;
}
