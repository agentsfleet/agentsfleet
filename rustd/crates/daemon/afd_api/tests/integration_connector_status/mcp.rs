//! Remote-server HTTP lifecycle through the tenant router and a real workspace vault.

use std::pin::Pin;
use std::sync::Arc;

use afd_connector::mcp::{AuthKind, McpProbe, ProbeTarget, ProbedTool};

use super::{Fixture, Fleet, Scope, ScopeSet, json_body, send};
use crate::harness::send_with_headers;
use http::{Method, StatusCode, header};
use serde_json::{Value, json};

#[tokio::test]
async fn mcp_settings_round_trip_with_versioned_edits_and_vault_references() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        &fixture.subject,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_owned_workspace(fixture.workspace.clone())
    .router();
    let token = Some(fixture.token.as_str());
    let list = format!("/v1/workspaces/{}/mcp-servers", fixture.workspace);
    let input = json!({"slug":"docs", "display_name":"Team docs", "auth_kind":"none",
        "endpoint_url":"https://docs.example.com/mcp", "enabled":true});
    let create = send(&router, Method::POST, &list, token, &input.to_string()).await;
    assert_eq!(create.status(), StatusCode::CREATED);
    let tag = create.headers()[header::ETAG]
        .to_str()
        .expect("strong tag")
        .to_owned();
    let server = json_body(create).await;
    assert_eq!(server.get("etag"), Some(&json!(tag)));
    let path = format!(
        "{list}/{}",
        server.get("id").and_then(Value::as_str).expect("server id")
    );
    let one = json_body(send(&router, Method::GET, &path, token, "").await).await;
    assert_eq!(one, server);
    let all = json_body(send(&router, Method::GET, &list, token, "").await).await;
    assert_eq!(all.get("items"), Some(&json!([server])));
    let duplicate = send(&router, Method::POST, &list, token, &input.to_string()).await;
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);

    fixture
        .seal_secret("docs-key", r#"{"token":"test-only"}"#)
        .await;
    let settings = json!({"display_name":"Private docs", "endpoint_url":"https://docs.example.com/v2/mcp",
        "enabled":false, "auth_kind":"header_secret", "auth_header":"X-Docs-Key", "secret_name":"docs-key"}).to_string();
    assert_version_required(&router, &path, token, &settings).await;
    let edited = send_with_headers(
        &router,
        Method::PATCH,
        &path,
        token,
        &settings,
        &[(header::IF_MATCH, &tag)],
    )
    .await;
    assert_eq!(edited.status(), StatusCode::OK);
    let edited = json_body(edited).await;
    assert_eq!(edited.get("display_name"), Some(&json!("Private docs")));
    assert_eq!(edited.get("enabled"), Some(&json!(false)));
    assert_eq!(edited.get("auth_header"), Some(&json!("X-Docs-Key")));
    assert_eq!(edited.get("secret_name"), Some(&json!("docs-key")));
    assert!(!edited.to_string().contains("test-only"));
    let stale = send_with_headers(
        &router,
        Method::PATCH,
        &path,
        token,
        &settings,
        &[(header::IF_MATCH, &tag)],
    )
    .await;
    assert_eq!(stale.status(), StatusCode::PRECONDITION_FAILED);
    let tag = edited
        .get("etag")
        .and_then(Value::as_str)
        .expect("updated tag");
    let tag = assert_partial_patch_preserves_secret_and_header(&router, &path, token, tag).await;
    let cleared = send_with_headers(
        &router,
        Method::PATCH,
        &path,
        token,
        r#"{"auth_kind":"none","auth_header":null,"secret_name":null}"#,
        &[(header::IF_MATCH, tag.as_str())],
    )
    .await;
    assert_eq!(cleared.status(), StatusCode::OK);
    let cleared = json_body(cleared).await;
    assert!(cleared.get("secret_name").is_none_or(Value::is_null));
    assert!(cleared.get("auth_header").is_none_or(Value::is_null));
    let cleared_tag = cleared.get("etag").and_then(Value::as_str).expect("tag");
    assert_invalid_patch_and_delete(&router, &list, &path, token, cleared_tag).await;
    fixture.cleanup().await;
}

async fn assert_partial_patch_preserves_secret_and_header(
    router: &axum::Router,
    path: &str,
    token: Option<&str>,
    tag: &str,
) -> String {
    let renamed = send_with_headers(
        router,
        Method::PATCH,
        path,
        token,
        r#"{"display_name":"Private docs renamed"}"#,
        &[(header::IF_MATCH, tag)],
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let renamed = json_body(renamed).await;
    assert_eq!(
        renamed.get("display_name"),
        Some(&json!("Private docs renamed"))
    );
    assert_eq!(renamed.get("auth_header"), Some(&json!("X-Docs-Key")));
    assert_eq!(renamed.get("secret_name"), Some(&json!("docs-key")));
    renamed
        .get("etag")
        .and_then(Value::as_str)
        .expect("renamed tag")
        .to_owned()
}

async fn assert_invalid_patch_and_delete(
    router: &axum::Router,
    list: &str,
    path: &str,
    token: Option<&str>,
    tag: &str,
) {
    for bad_patch in [
        json!({"auth_kind":"unknown"}).to_string(),
        json!({"display_name":"x".repeat(200)}).to_string(),
    ] {
        let bad = send_with_headers(
            router,
            Method::PATCH,
            path,
            token,
            &bad_patch,
            &[(header::IF_MATCH, tag)],
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        send(
            router,
            Method::GET,
            &format!("{list}/not-a-uuid"),
            token,
            ""
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(router, Method::DELETE, path, token, "").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(router, Method::GET, path, token, "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(router, Method::POST, &format!("{path}/probe"), token, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn invalid_remote_settings_cannot_create_a_workspace_connection() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        &fixture.subject,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_owned_workspace(fixture.workspace.clone())
    .router();
    let token = Some(fixture.token.as_str());
    let list = format!("/v1/workspaces/{}/mcp-servers", fixture.workspace);
    let base = json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none"});
    for (field, invalid) in [
        ("slug", "Docs Team"),
        ("display_name", " "),
        ("endpoint_url", "docs.example.com"),
        ("auth_kind", "unknown"),
        ("secret_name", "unexpected"),
    ] {
        let mut settings = base.clone();
        settings
            .as_object_mut()
            .expect("settings object")
            .insert(field.into(), json!(invalid));
        let response = send(&router, Method::POST, &list, token, &settings.to_string()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{field}");
    }
    for auth in [
        json!({"auth_kind":"bearer_secret","secret_name":"docs-key","auth_header":"X-Docs-Key"}),
        json!({"auth_kind":"header_secret","secret_name":"docs-key"}),
        json!({"auth_kind":"header_secret","secret_name":"x".repeat(65),"auth_header":"X-Docs-Key"}),
    ] {
        let mut settings = base.clone();
        settings
            .as_object_mut()
            .expect("settings object")
            .extend(auth.as_object().expect("auth object").clone());
        let response = send(&router, Method::POST, &list, token, &settings.to_string()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{auth}");
        let error = json_body(response).await;
        assert!(error.to_string().contains("UZ-REQ-001"), "{error}");
    }
    let mut credential = base;
    let fields = credential.as_object_mut().expect("settings object");
    fields.insert("auth_kind".into(), json!("bearer_secret"));
    fields.insert("secret_name".into(), json!("missing-secret"));
    let missing = send(&router, Method::POST, &list, token, &credential.to_string()).await;
    let body = json_body(missing).await;
    assert!(body.to_string().contains("UZ-MCP-004"), "{body}");
    let oversized_create = json!({
        "slug": "too-long",
        "display_name": "x".repeat(200),
        "endpoint_url": "https://docs.example.com/mcp",
        "auth_kind": "none",
        "enabled": true
    });
    assert_eq!(
        send(
            &router,
            Method::POST,
            &list,
            token,
            &oversized_create.to_string()
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let listed = json_body(send(&router, Method::GET, &list, token, "").await).await;
    assert_eq!(listed.get("items"), Some(&json!([])));
    fixture.cleanup().await;
}

async fn assert_version_required(
    router: &axum::Router,
    path: &str,
    token: Option<&str>,
    settings: &str,
) {
    let missing_tag = send(router, Method::PATCH, path, token, settings).await;
    assert_eq!(missing_tag.status(), StatusCode::PRECONDITION_REQUIRED);
    for invalid in ["unquoted", "\"invalid\"", "\"0\""] {
        let response = send_with_headers(
            router,
            Method::PATCH,
            path,
            token,
            settings,
            &[(header::IF_MATCH, invalid)],
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let bad_patch_name = json!({"display_name": "x".repeat(200)}).to_string();
    assert_eq!(
        send_with_headers(
            router,
            Method::PATCH,
            path,
            token,
            &bad_patch_name,
            &[(header::IF_MATCH, "\"1\"")]
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let bad_patch_auth = json!({"auth_kind": "bogus"}).to_string();
    assert_eq!(
        send_with_headers(
            router,
            Method::PATCH,
            path,
            token,
            &bad_patch_auth,
            &[(header::IF_MATCH, "\"1\"")]
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
}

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

#[tokio::test]
async fn successful_connection_test_returns_the_catalog_and_persists_probe_status() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture
        .seal_secret("docs-key", r#"{"access_token":"docs-fixture"}"#)
        .await;
    let router = Fleet::live(
        fixture.database.clone(),
        &fixture.subject,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_owned_workspace(fixture.workspace.clone())
    .with_mcp_probe(Arc::new(DocsProbe))
    .router();
    let token = Some(fixture.token.as_str());
    let list = format!("/v1/workspaces/{}/mcp-servers", fixture.workspace);
    let settings = json!({"slug":"docs","display_name":"Docs","auth_kind":"bearer_secret","secret_name":"docs-key",
        "endpoint_url":"https://docs.example.com/mcp","enabled":true});
    let created = send(&router, Method::POST, &list, token, &settings.to_string()).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let server = json_body(created).await;
    let path = format!(
        "{list}/{}",
        server.get("id").and_then(Value::as_str).expect("server id")
    );
    let tested = send(&router, Method::POST, &format!("{path}/probe"), token, "").await;
    assert_eq!(tested.status(), StatusCode::OK);
    let result = json_body(tested).await;
    assert_eq!(result.get("ok"), Some(&json!(true)));
    assert_eq!(result.get("tool_count"), Some(&json!(1)));
    assert_eq!(
        result.get("tools"),
        Some(&json!([{"name":"search_pages","description":"Search pages"}]))
    );
    assert!(result.get("latency_ms").is_some_and(Value::is_u64));
    assert_eq!(result.get("error"), Some(&Value::Null));
    let status = json_body(send(&router, Method::GET, &path, token, "").await).await;
    assert_eq!(status.get("cached_tool_count"), Some(&json!(1)));
    assert!(status.get("last_probed_at").is_some_and(Value::is_string));
    assert_eq!(status.get("last_probe_error"), Some(&Value::Null));
    fixture.cleanup().await;
}
