#![expect(
    clippy::expect_used,
    reason = "unit tests assert decoded MCP server rows directly"
)]

use serde_json::json;

use super::EnabledMcpRow;
use crate::mcp::AuthKind;

#[test]
fn enabled_mcp_row_decodes_custom_and_unknown_auth_kind_rows() {
    let row = EnabledMcpRow {
        app: None,
        slug: "docs".to_owned(),
        display_name: "Docs MCP".to_owned(),
        endpoint_url: "https://docs.example.test/mcp".to_owned(),
        auth_kind: "header_secret".to_owned(),
        secret_name: Some("mcp:01900000-0000-7000-8000-000000000001".to_owned()),
        auth_header: Some("x-docs-key".to_owned()),
    };
    assert!(format!("{row:?}").contains("docs"));
    let cloned = row.clone().into_enabled();
    let custom = row.into_enabled().expect("custom server decodes");
    assert_eq!(cloned.as_ref(), Some(&custom));
    assert_eq!(custom.provider, None);
    assert_eq!(custom.slug, "docs");
    assert_eq!(custom.auth_kind, AuthKind::HeaderSecret);
    assert_eq!(custom.auth_header.as_deref(), Some("x-docs-key"));

    let fallback = EnabledMcpRow {
        app: None,
        slug: "public".to_owned(),
        display_name: "Public MCP".to_owned(),
        endpoint_url: "https://public.example.test/mcp".to_owned(),
        auth_kind: "unrecognized".to_owned(),
        secret_name: None,
        auth_header: None,
    }
    .into_enabled()
    .expect("unknown auth kind falls back to none");
    assert_eq!(fallback.auth_kind, AuthKind::None);
}

#[test]
fn enabled_mcp_row_decodes_valid_hosted_app_and_skips_unusable_manifest() {
    let manifest = crate::registry::test_apps::app_entry("example-mcp");
    let hosted = EnabledMcpRow {
        app: Some(manifest),
        slug: "example-mcp".to_owned(),
        display_name: "Example".to_owned(),
        endpoint_url: "https://mcp.example-mcp.example/mcp".to_owned(),
        auth_kind: "bearer_secret".to_owned(),
        secret_name: Some("example-mcp".to_owned()),
        auth_header: None,
    }
    .into_enabled()
    .expect("valid hosted manifest decodes");
    assert_eq!(
        hosted.provider.map(crate::Provider::id),
        Some("example-mcp")
    );
    assert_eq!(hosted.auth_kind, AuthKind::BearerSecret);

    let corrupt = EnabledMcpRow {
        app: Some(json!({"resource": "http://insecure.example/mcp"})),
        slug: "broken-mcp".to_owned(),
        display_name: "Broken".to_owned(),
        endpoint_url: "https://broken.example.test/mcp".to_owned(),
        auth_kind: "bearer_secret".to_owned(),
        secret_name: Some("broken-mcp".to_owned()),
        auth_header: None,
    }
    .into_enabled();
    assert!(
        corrupt.is_none(),
        "unusable catalog manifest must be skipped"
    );
}
