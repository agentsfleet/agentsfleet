//! Pre-store validation for workspace remote MCP server creation payloads.
#![cfg(feature = "test-util")]

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::json;

use crate::harness::{Fleet, OWNED_WORKSPACE, code_of, problem, send};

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
            "Slug",
            json!({"slug":"Docs Team","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none"}),
        ),
        (
            "Display name",
            json!({"slug":"docs","display_name":" ","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none"}),
        ),
        (
            "Endpoint URL",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"docs.example.com","auth_kind":"none"}),
        ),
        (
            "Authentication",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"unknown"}),
        ),
        (
            "no authentication",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"none","token":"unexpected"}),
        ),
        (
            "Display name",
            json!({"slug":"too-long","display_name":"x".repeat(1_048_577),"endpoint_url":"https://docs.example.com/mcp","auth_kind":"none","enabled":true}),
        ),
        (
            "Endpoint URL",
            json!({"slug":"too-long","display_name":"Docs","endpoint_url":format!("https://docs.example.com/{}", "x".repeat(1_048_576)),"auth_kind":"none"}),
        ),
        (
            "Header name",
            json!({"slug":"docs","display_name":"Docs","endpoint_url":"https://docs.example.com/mcp","auth_kind":"header_secret","token":"docs-key","auth_header":""}),
        ),
    ];
    for (field, body) in invalid_fields {
        let resp = send(
            &router,
            Method::POST,
            &list,
            Some(TENANT_KEY),
            &body.to_string(),
        )
        .await;
        let (status, code, detail) = problem(resp).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}");
        assert!(detail.contains(field), "{field}: {detail}");
        let expected = if field == "Endpoint URL" {
            "UZ-MCP-003"
        } else {
            "UZ-REQ-001"
        };
        assert_eq!(code, expected, "{field}");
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
