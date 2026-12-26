//! Live Postgres CRUD and probe proofs for workspace remote HTTP MCP servers.
//!
//! Named `test_integration_*` so the unit lane compiles and lints it without a live
//! database; `make test-integration` runs it against Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail loudly"
)]

pub(crate) mod fixture;
mod probe_and_edges;
mod scope_and_managed;

use af_core::error_code;
use af_crypto::secret::SecretString;
use afd_app::mcp::{AuthKind, McpEndpointUrl, McpServerPatch, McpSlug, NewMcpServer};
use afd_app::registry::test_apps::{app_entry, publish_app};
use afd_db::test_util::TestDatabase;

use self::fixture::{Fixture, NOW, sample_server};

#[tokio::test]
async fn should_require_inline_token_for_authenticated_mcp_server() {
    let fx = Fixture::setup().await;
    let err = fx
        .servers
        .create(
            &fx.tenant,
            NewMcpServer {
                slug: McpSlug::parse("sentry").expect("slug"),
                display_name: "Sentry".to_owned(),
                endpoint_url: McpEndpointUrl::parse("https://mcp.sentry.dev/mcp").expect("url"),
                auth_kind: AuthKind::BearerSecret,
                token: None,
                auth_header: None,
                enabled: true,
            },
            NOW,
        )
        .await
        .expect_err("authenticated server without inline token must fail");
    assert_eq!(err.code(), error_code::MCP_SECRET_NOT_FOUND);
    fx.cleanup().await;
}

#[tokio::test]
async fn should_keep_saved_token_on_matching_route_and_require_rotation_on_route_change() {
    let fx = Fixture::setup().await;
    let created = fx
        .servers
        .create(
            &fx.tenant,
            NewMcpServer {
                slug: McpSlug::parse("custom-hdr").expect("slug"),
                display_name: "Custom Header".to_owned(),
                endpoint_url: McpEndpointUrl::parse("https://mcp.sentry.dev/mcp").expect("url"),
                auth_kind: AuthKind::HeaderSecret,
                token: Some(SecretString::new("sntry_live_token".to_owned())),
                auth_header: Some("X-API-Key".to_owned()),
                enabled: true,
            },
            NOW,
        )
        .await
        .expect("create header-auth server");
    let token_key = created.secret_name.clone().expect("inline mcp token key");
    assert!(token_key.starts_with("mcp:"));

    // Blank edit with same normalized HTTPS URL + case-insensitive header keeps saved token.
    let kept = fx
        .servers
        .update(
            &fx.tenant,
            &created.id,
            McpServerPatch {
                display_name: Some("Custom Header Renamed".to_owned()),
                endpoint_url: Some(
                    McpEndpointUrl::parse("https://MCP.SENTRY.DEV/mcp").expect("url"),
                ),
                auth_kind: Some(AuthKind::HeaderSecret),
                auth_header: Some(Some("x-api-key".to_owned())),
                token: None,
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("blank edit on matching route keeps token");
    assert_eq!(kept.secret_name.as_deref(), Some(token_key.as_str()));

    // Changing endpoint, auth kind, or header name without a replacement token is refused.
    for patch in [
        McpServerPatch {
            endpoint_url: Some(McpEndpointUrl::parse("https://other.example/mcp").expect("url")),
            ..McpServerPatch::default()
        },
        McpServerPatch {
            auth_kind: Some(AuthKind::BearerSecret),
            auth_header: Some(None),
            ..McpServerPatch::default()
        },
        McpServerPatch {
            auth_header: Some(Some("X-Other-Key".to_owned())),
            ..McpServerPatch::default()
        },
    ] {
        let err = fx
            .servers
            .update(&fx.tenant, &created.id, patch, NOW)
            .await
            .expect_err("routing change without replacement token must fail");
        assert_eq!(err.code(), error_code::MCP_SECRET_NOT_FOUND);
    }

    // Saving with no authentication removes the saved token from vault.tenant_secrets.
    let downgraded = fx
        .servers
        .update(
            &fx.tenant,
            &created.id,
            McpServerPatch {
                auth_kind: Some(AuthKind::None),
                auth_header: Some(None),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("switch to auth_kind none");
    assert!(downgraded.secret_name.is_none());
    assert!(
        fx.vault
            .tenant_load_with_kind(&fx.tenant, &token_key)
            .await
            .expect("vault load")
            .is_none(),
        "switching to auth_kind=none must delete the saved inline token"
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn should_reject_duplicate_mcp_slug() {
    let fx = Fixture::setup().await;
    fx.servers
        .create(&fx.tenant, sample_server("docs", None), NOW)
        .await
        .expect("first create");
    let err = fx
        .servers
        .create(&fx.tenant, sample_server("docs", None), NOW)
        .await
        .expect_err("duplicate slug must fail");
    assert_eq!(err.code(), error_code::MCP_SLUG_TAKEN);
    fx.cleanup().await;
}

/// A sign-in writes its server under the app's id, so that slug is the app's.
/// An app with no server of its own leaves its name free.
#[tokio::test]
async fn should_reject_a_hosted_apps_id_as_a_slug() {
    let fx = Fixture::setup().await;
    let app = publish_app(&TestDatabase::shared(), app_entry("amber-otter-mcp")).await;
    let err = fx
        .servers
        .create(&fx.tenant, sample_server(app.id(), None), NOW)
        .await
        .expect_err("a hosted app's id must fail");
    assert_eq!(err.code(), error_code::MCP_SLUG_TAKEN);
    fx.servers
        .create(&fx.tenant, sample_server("github", None), NOW)
        .await
        .expect("no sign-in to GitHub writes a server");
    fx.cleanup().await;
}

#[tokio::test]
async fn test_integration_mcp_probe_discovers_tools() {
    let fx = Fixture::setup().await;
    let created = fx
        .servers
        .create(
            &fx.tenant,
            sample_server("sentry", Some("sntry_live_token")),
            NOW,
        )
        .await
        .expect("create");
    assert_eq!(created.cached_tool_count, 0);
    assert!(created.last_probed_at.is_none());

    let outcome = fx
        .servers
        .probe(&fx.tenant, &created.id, NOW)
        .await
        .expect("probe succeeds");
    assert_eq!(outcome.tool_count, 2);
    assert!(
        outcome
            .tools
            .iter()
            .all(|tool| !tool.name.contains("sntry_live_token")
                && !tool.description.contains("sntry_live_token"))
    );
    assert_eq!(
        outcome.tools.first().map(|t| t.name.as_str()),
        Some("search_issues")
    );
    assert_refreshed_and_cleared(&fx, &created.id).await;
    fx.cleanup().await;
}

async fn assert_refreshed_and_cleared(fx: &Fixture, id: &af_core::id::Uuid7) {
    let refreshed = fx.servers.get(&fx.tenant, id).await.expect("get");
    assert_eq!(refreshed.cached_tool_count, 2);
    assert_eq!(refreshed.last_probed_at, Some(NOW));
    assert!(refreshed.last_probe_error.is_none());

    let enabled = fx
        .servers
        .list_enabled(&fx.tenant)
        .await
        .expect("list_enabled");
    assert_eq!(enabled.len(), 1);
    assert_eq!(enabled.first().map(|s| s.slug.as_str()), Some("sentry"));

    let changed = fx
        .servers
        .update(
            &fx.tenant,
            id,
            McpServerPatch {
                endpoint_url: Some(
                    McpEndpointUrl::parse("https://docs.example.org/mcp").expect("url"),
                ),
                token: Some(SecretString::new("rotated_token".to_owned())),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("update endpoint with rotated token");
    assert_eq!(changed.cached_tool_count, 0);
    assert!(changed.last_probed_at.is_none());
    assert!(changed.last_probe_error.is_none());
}

#[tokio::test]
async fn test_integration_mcp_patch_rejects_stale_etag() {
    let fx = Fixture::setup().await;
    let created = fx
        .servers
        .create(&fx.tenant, sample_server("linear-mcp", None), NOW)
        .await
        .expect("create");
    assert_eq!(created.resource_version, 1);
    assert_disable_and_stale_refusal(&fx, &created.id).await;
    assert!(
        fx.servers
            .delete(&fx.tenant, &created.id)
            .await
            .expect("delete")
    );
    fx.cleanup().await;
}

async fn assert_disable_and_stale_refusal(fx: &Fixture, id: &af_core::id::Uuid7) {
    let updated = fx
        .servers
        .update(
            &fx.tenant,
            id,
            McpServerPatch {
                enabled: Some(false),
                expected_version: Some(1),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("update with current version");
    assert_eq!(updated.resource_version, 2);
    assert!(!updated.enabled);
    assert_eq!(
        fx.servers
            .list_enabled(&fx.tenant)
            .await
            .expect("list_enabled")
            .len(),
        0
    );

    let stale = fx
        .servers
        .update(
            &fx.tenant,
            id,
            McpServerPatch {
                display_name: Some("Stale".to_owned()),
                expected_version: Some(1),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect_err("stale If-Match version must fail");
    assert_eq!(stale.code(), error_code::FLEET_STALE);
}

#[tokio::test]
async fn deleting_a_custom_server_removes_only_its_own_tenant_token() {
    let owner = Fixture::setup().await;
    let other = Fixture::setup().await;
    let server = owner
        .servers
        .create(
            &owner.tenant,
            sample_server("docs", Some("fixture-token")),
            NOW,
        )
        .await
        .expect("create token-backed server");
    let key = server.secret_name.as_deref().expect("inline token key");
    let kind = afd_vault::Kind::McpToken;
    other
        .seed_tenant_secret(key, kind, r#"{"token":"other-fixture"}"#)
        .await;

    let exists = |tenant| owner.vault.tenant_exists_with_kind(tenant, key, kind);
    assert!(
        !other
            .servers
            .delete(&other.tenant, &server.id)
            .await
            .expect("foreign id")
    );
    assert!(
        exists(&owner.tenant)
            .await
            .expect("owner token survived foreign deletion")
    );
    assert!(
        owner
            .servers
            .delete(&owner.tenant, &server.id)
            .await
            .expect("authorized removal")
    );
    assert!(
        !exists(&owner.tenant)
            .await
            .expect("deleted server must leave no token")
    );
    assert!(
        exists(&other.tenant)
            .await
            .expect("same key in another tenant is independent")
    );
    assert!(
        !owner
            .servers
            .delete(&owner.tenant, &server.id)
            .await
            .expect("repeat removal")
    );
    other.cleanup().await;
    owner.cleanup().await;
}
