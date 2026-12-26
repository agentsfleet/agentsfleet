//! Successful MCP server probe returns tool catalog and records probe status.

use std::pin::Pin;
use std::sync::Arc;

use afd_connector::mcp::{AuthKind, McpProbe, ProbeTarget, ProbedTool};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Fixture, Fleet, Scope, ScopeSet, json_body, send};

#[derive(Debug)]
struct DocsProbe;

impl McpProbe for DocsProbe {
    fn probe<'a>(
        &'a self,
        target: &'a ProbeTarget<'a>,
    ) -> Pin<Box<dyn Future<Output = afd_connector::Result<Vec<ProbedTool>>> + Send + 'a>> {
        Box::pin(async move {
            assert_eq!(target.endpoint_url, "https://docs.example.com/mcp");
            assert_eq!(target.auth_kind, AuthKind::BearerSecret);
            assert_eq!(
                target
                    .secret_token
                    .map(af_crypto::secret::SecretString::expose),
                Some("docs-fixture")
            );
            Ok(vec![ProbedTool {
                name: "search_pages".to_owned(),
                description: "Search pages".to_owned(),
            }])
        })
    }
}

async fn create_docs_mcp_server(
    fixture: &Fixture,
    router: &axum::Router,
    token: Option<&str>,
) -> String {
    let qs = format!("?workspace_id={}", fixture.workspace);
    let list = format!("/v1/tenants/me/mcp-servers{qs}");
    let settings = json!({
        "slug": "docs",
        "display_name": "Docs",
        "auth_kind": "bearer_secret",
        "token": "docs-fixture",
        "endpoint_url": "https://docs.example.com/mcp",
        "enabled": true,
    });
    let created = send(router, Method::POST, &list, token, &settings.to_string()).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let server = json_body(created).await;
    server
        .get("id")
        .and_then(Value::as_str)
        .expect("server id")
        .to_owned()
}

#[tokio::test]
async fn successful_connection_test_returns_the_catalog_and_persists_probe_status() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        &fixture.subject,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_live_api_key(&fixture.token, &fixture.subject)
    .with_owned_workspace(fixture.workspace.clone())
    .with_mcp_probe(Arc::new(DocsProbe))
    .router();
    let token = Some(fixture.token.as_str());
    let id = create_docs_mcp_server(&fixture, &router, token).await;
    let qs = format!("?workspace_id={}", fixture.workspace);
    let path = format!("/v1/tenants/me/mcp-servers/{id}{qs}");
    let probe_path = format!("/v1/tenants/me/mcp-servers/{id}/probe{qs}");
    let tested = send(&router, Method::POST, &probe_path, token, "").await;
    assert_eq!(tested.status(), StatusCode::OK);
    let result = json_body(tested).await;
    assert_eq!(
        (
            result.get("ok"),
            result.get("tool_count"),
            result.get("error")
        ),
        (Some(&json!(true)), Some(&json!(1)), Some(&Value::Null))
    );
    assert_eq!(
        result.get("tools"),
        Some(&json!([{"name":"search_pages","description":"Search pages"}]))
    );
    assert!(result.get("latency_ms").is_some_and(Value::is_u64));
    let status = json_body(send(&router, Method::GET, &path, token, "").await).await;
    assert_eq!(
        (
            status.get("cached_tool_count"),
            status.get("last_probe_error")
        ),
        (Some(&json!(1)), Some(&Value::Null))
    );
    assert!(status.get("last_probed_at").is_some_and(Value::is_string));
    fixture.cleanup().await;
}
