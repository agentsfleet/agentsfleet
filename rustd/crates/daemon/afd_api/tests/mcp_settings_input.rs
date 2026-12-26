//! Pre-store validation for workspace remote MCP server creation payloads.
#![cfg(feature = "test-util")]

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::json;

use crate::harness::{Fleet, OWNED_WORKSPACE, code_of, send};

/// A tenant API key shaped as the authenticator classifies one.
const TENANT_KEY: &str = "ak_6c706c706c706c706c706c706c706c706c706c706c706c706c706c706c706c70";

/// The subject the fixture credential resolves to.
const SUBJECT: &str = "user_2mcp_settings_input";

/// Invalid remote MCP server payloads are refused before touching the vault or store.
#[tokio::test]
async fn invalid_remote_mcp_settings_are_refused_before_the_store() {
    let router = Fleet::new()
        .with_person(TENANT_KEY, SUBJECT, ScopeSet::from_scopes(&Scope::ALL))
        .router();
    let list = format!("/v1/tenants/me/mcp-servers?workspace_id={OWNED_WORKSPACE}");

    let invalid_fields = [
        (
            "slug",
            json!({"slug":"Docs Team","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none"}),
        ),
        (
            "display_name",
            json!({"slug":"docs","display_name":" ","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none"}),
        ),
        (
            "endpoint_url",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"docs.example.com","auth_kind":"none"}),
        ),
        (
            "auth_kind",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"unknown"}),
        ),
        (
            "token_with_none",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none","token":"unexpected"}),
        ),
        (
            "oversized_display_name",
            json!({"slug":"too-long","display_name":"x".repeat(200),"endpoint_url":"https://docs.example.com/mcp","auth_kind":"none","enabled":true}),
        ),
    ];
    for (label, body) in invalid_fields {
        let resp = send(
            &router,
            Method::POST,
            &list,
            Some(TENANT_KEY),
            &body.to_string(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{label}");
    }

    let invalid_auth = [
        (
            "UZ-REQ-001",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"bearer_secret","token":"tok","auth_header":"X-Docs-Key"}),
        ),
        (
            "UZ-REQ-001",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"header_secret","token":"tok"}),
        ),
        (
            "UZ-MCP-004",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"bearer_secret"}),
        ),
    ];
    for (expected_code, body) in invalid_auth {
        let resp = send(
            &router,
            Method::POST,
            &list,
            Some(TENANT_KEY),
            &body.to_string(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(code_of(resp).await, expected_code, "{body}");
    }
}
