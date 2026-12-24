//! Live Postgres CRUD and probe proofs for workspace remote HTTP MCP servers.
//!
//! Named `integration_*` so the unit lane compiles and lints it without a live
//! database; `make test-integration` runs it against Postgres.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail loudly"
)]

pub(crate) mod fixture;
mod probe_and_edges;

use af_core::error_code;
use afd_connector::mcp::{McpEndpointUrl, McpServerPatch};
use afd_connector::registry::test_apps::{app_entry, publish_app};
use afd_db::test_util::TestDatabase;
use afd_vault::Kind;

use self::fixture::{Fixture, NOW, sample_server};

#[tokio::test]
async fn should_reject_missing_mcp_secret() {
    let fx = Fixture::setup().await;
    let err = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("sentry", Some("missing-key")),
            NOW,
        )
        .await
        .expect_err("missing vault secret must fail");
    assert_eq!(err.code(), error_code::MCP_SECRET_NOT_FOUND);
    fx.cleanup().await;
}

#[tokio::test]
async fn model_keys_and_platform_handles_cannot_be_used_as_mcp_credentials() {
    let fx = Fixture::setup().await;
    fx.seed_secret(
        "model-key",
        Kind::ProviderKey,
        r#"{"provider":"openai","api_key":"example"}"#,
    )
    .await;
    fx.seed_secret(
        "github",
        Kind::Connection,
        r#"{"integration":"github","token":"example"}"#,
    )
    .await;
    for name in ["model-key", "github"] {
        let refusal = fx
            .servers
            .create(&fx.workspace, sample_server("remote", Some(name)), NOW)
            .await
            .expect_err("credential is not eligible");
        assert_eq!(refusal.code(), error_code::MCP_SECRET_NOT_FOUND);
    }
    fx.cleanup().await;
}

#[tokio::test]
async fn should_reject_duplicate_mcp_slug() {
    let fx = Fixture::setup().await;
    fx.servers
        .create(&fx.workspace, sample_server("docs", None), NOW)
        .await
        .expect("first create");
    let err = fx
        .servers
        .create(&fx.workspace, sample_server("docs", None), NOW)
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
        .create(&fx.workspace, sample_server(app.id(), None), NOW)
        .await
        .expect_err("a hosted app's id must fail");
    assert_eq!(err.code(), error_code::MCP_SLUG_TAKEN);
    fx.servers
        .create(&fx.workspace, sample_server("github", None), NOW)
        .await
        .expect("no sign-in to GitHub writes a server");
    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_probe_discovers_tools() {
    let fx = Fixture::setup().await;
    fx.seed_secret(
        "sentry-tok",
        Kind::CustomSecret,
        r#"{"token":"sntry_live_token"}"#,
    )
    .await;
    let created = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("sentry", Some("sentry-tok")),
            NOW,
        )
        .await
        .expect("create");
    assert_eq!(created.cached_tool_count, 0);
    assert!(created.last_probed_at.is_none());

    let outcome = fx
        .servers
        .probe(&fx.workspace, &created.id, NOW)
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
    let refreshed = fx.servers.get(&fx.workspace, id).await.expect("get");
    assert_eq!(refreshed.cached_tool_count, 2);
    assert_eq!(refreshed.last_probed_at, Some(NOW));
    assert!(refreshed.last_probe_error.is_none());

    let enabled = fx
        .servers
        .list_enabled(&fx.workspace)
        .await
        .expect("list_enabled");
    assert_eq!(enabled.len(), 1);
    assert_eq!(enabled.first().map(|s| s.slug.as_str()), Some("sentry"));

    let changed = fx
        .servers
        .update(
            &fx.workspace,
            id,
            McpServerPatch {
                endpoint_url: Some(
                    McpEndpointUrl::parse("https://docs.example.org/mcp").expect("url"),
                ),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("update endpoint");
    assert_eq!(changed.cached_tool_count, 0);
    assert!(changed.last_probed_at.is_none());
    assert!(changed.last_probe_error.is_none());
}

#[tokio::test]
async fn integration_mcp_patch_rejects_stale_etag() {
    let fx = Fixture::setup().await;
    let created = fx
        .servers
        .create(&fx.workspace, sample_server("linear-mcp", None), NOW)
        .await
        .expect("create");
    assert_eq!(created.resource_version, 1);
    assert_disable_and_stale_refusal(&fx, &created.id).await;
    assert!(
        fx.servers
            .delete(&fx.workspace, &created.id)
            .await
            .expect("delete")
    );
    fx.cleanup().await;
}

async fn assert_disable_and_stale_refusal(fx: &Fixture, id: &af_core::id::Uuid7) {
    let updated = fx
        .servers
        .update(
            &fx.workspace,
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
            .list_enabled(&fx.workspace)
            .await
            .expect("list_enabled")
            .len(),
        0
    );

    let stale = fx
        .servers
        .update(
            &fx.workspace,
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
