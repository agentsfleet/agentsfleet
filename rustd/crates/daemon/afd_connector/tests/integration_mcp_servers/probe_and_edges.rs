//! Probe failure, stale-probe, credential-removal, and store edge proofs.
use std::sync::Arc;

use af_core::error_code;
use af_crypto::entropy::Entropy;
use afd_connector::mcp::{AuthKind, EnabledMcpServer, McpServerPatch, McpServers};
use afd_vault::{Kind, SecretName};

use super::fixture::{Fixture, NOW, StubProbe, sample_server};

#[tokio::test]
async fn integration_mcp_probe_upstream_failure() {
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
    fx.probe.set_fail(true);

    let err = fx
        .servers
        .probe(&fx.workspace, &created.id, NOW)
        .await
        .expect_err("failing upstream returns UZ-MCP-005");
    assert_eq!(err.code(), error_code::MCP_PROBE_FAILED);

    let refreshed = fx
        .servers
        .get(&fx.workspace, &created.id)
        .await
        .expect("get");
    assert_eq!(refreshed.cached_tool_count, 0);
    assert_eq!(refreshed.last_probed_at, Some(NOW));
    assert!(refreshed.last_probe_error.is_some());
    fx.cleanup().await;
}

#[tokio::test]
async fn a_stale_probe_cannot_overwrite_the_updated_server() {
    let fx = Fixture::setup().await;
    fx.seed_secret(
        "service-tok",
        Kind::CustomSecret,
        r#"{"token":"sntry_live_token"}"#,
    )
    .await;
    let original = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("tracker", Some("service-tok")),
            NOW,
        )
        .await
        .expect("create server");
    let renamed = fx
        .servers
        .update(
            &fx.workspace,
            &original.id,
            McpServerPatch {
                display_name: Some("Renamed tracker".to_owned()),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("rename server");
    let conflict = fx
        .servers
        .probe_record(&original, NOW)
        .await
        .expect_err("stale success is discarded");
    assert_eq!(conflict.code(), error_code::FLEET_STALE);
    fx.probe.set_fail(true);
    let failed = fx
        .servers
        .probe_record(&original, NOW)
        .await
        .expect_err("upstream failure");
    assert_eq!(failed.code(), error_code::MCP_PROBE_FAILED);
    assert_eq!(
        fx.servers
            .get(&fx.workspace, &renamed.id)
            .await
            .expect("read server"),
        renamed
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn a_server_with_an_incomplete_or_removed_credential_cannot_probe() {
    let fx = Fixture::setup().await;
    let key = "service-tok";
    fx.seed_secret(
        key,
        Kind::CustomSecret,
        r#"{"host":"mcp.sentry.dev","headers":{"X-Other":"v"}}"#,
    )
    .await;
    let server = fx
        .servers
        .create(&fx.workspace, sample_server("tracker", Some(key)), NOW)
        .await
        .expect("create server with existing vault credential");
    let probe = || fx.servers.probe(&fx.workspace, &server.id, NOW);
    let absent_token = probe().await.expect_err("credential has no token");
    assert_eq!(absent_token.code(), error_code::MCP_PROBE_FAILED);
    fx.vault
        .directory()
        .delete(&fx.workspace, &SecretName::parse(key).expect("key"))
        .await
        .expect("remove credential");
    let deleted = probe().await.expect_err("credential was removed");
    assert_eq!(deleted.code(), error_code::MCP_SECRET_NOT_FOUND);
    let default_store = McpServers::new(
        fx.database.clone(),
        fx.vault.clone(),
        Entropy::new(),
        afd_identity::direct(std::time::Duration::from_secs(2))
            .build()
            .expect("client"),
    );
    assert_eq!(
        default_store
            .list(&fx.workspace)
            .await
            .expect("list via production constructor")
            .len(),
        1
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_hosted_refresh_and_destination_guard() {
    let fx = Fixture::setup().await;
    let err = fx
        .servers
        .refresh_credential(&fx.workspace, Some("notion-mcp"), NOW)
        .await
        .expect_err("hosted refresh without OAuth app must fail");
    assert_eq!(err.code(), error_code::MCP_PROBE_FAILED);

    let mismatched = EnabledMcpServer {
        provider: afd_connector::Provider::parse("notion-mcp"),
        slug: "notion-bad".to_owned(),
        display_name: "Bad Notion".to_owned(),
        endpoint_url: "https://evil.example/mcp".to_owned(),
        auth_kind: AuthKind::BearerSecret,
        secret_name: Some("notion-mcp".to_owned()),
        auth_header: None,
    };
    assert_eq!(
        fx.servers
            .prepare_enabled(&fx.workspace, vec![mismatched])
            .await
            .len(),
        0
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn integration_mcp_anon_probe_and_jira_forget_cleanup() {
    let fx = Fixture::setup().await;
    let mut anon = fx
        .servers
        .create(&fx.workspace, sample_server("anon-mcp", None), NOW)
        .await
        .expect("create anonymous server");
    let anon_store = McpServers::with_probe(
        fx.database.clone(),
        fx.vault.clone(),
        Entropy::new(),
        Arc::new(StubProbe::new("")),
    );
    let outcome = anon_store
        .probe_record(&anon, NOW)
        .await
        .expect("probe anonymous server");
    assert_ne!(outcome.tools.len(), 0);

    anon.auth_kind = AuthKind::BearerSecret;
    anon.secret_name = None;
    let missing = anon_store
        .probe_record(&anon, NOW)
        .await
        .expect_err("missing secret name");
    assert_eq!(missing.code(), error_code::MCP_SECRET_NOT_FOUND);
    anon.secret_name = Some("INVALID SECRET!".to_owned());
    let invalid = anon_store
        .probe_record(&anon, NOW)
        .await
        .expect_err("invalid secret name");
    assert_eq!(invalid.code(), error_code::MCP_SECRET_NOT_FOUND);

    let grants = afd_connector::Grants::new(fx.vault.clone(), fx.database.clone(), Entropy::new());
    fx.seed_secret(
        "jira-webhook-secret",
        Kind::WebhookSecret,
        r#"{"webhook_secret":"whsec"}"#,
    )
    .await;
    fx.seed_secret(
        "other-host-secret",
        Kind::CustomSecret,
        r#"{"host":"other.example.test","token":"tok"}"#,
    )
    .await;
    let wrong_host = fx
        .servers
        .create(
            &fx.workspace,
            sample_server("wrong-host", Some("other-host-secret")),
            NOW,
        )
        .await
        .expect_err("host-bound custom secret must match MCP endpoint host");
    assert_eq!(wrong_host.code(), error_code::INVALID_REQUEST);
    let _ = grants
        .forget(&fx.workspace, afd_connector::Provider::Jira)
        .await
        .expect("forget Jira removes webhook secret");
    fx.cleanup().await;
}
