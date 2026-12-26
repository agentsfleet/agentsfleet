//! Probe failure, stale-probe, credential-removal, and store edge proofs.
use std::sync::Arc;

use af_core::error_code;
use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use afd_connector::mcp::{AuthKind, EnabledMcpServer, McpEndpointUrl, McpServerPatch, McpServers};
use afd_connector::registry::test_apps::{app_entry, publish_app};
use afd_db::test_util::{TestDatabase, mint_id};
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
    assert_eq!(
        refreshed.last_probe_error.as_deref(),
        Some("MCP server rejected the request"),
        "what the probe met, whole"
    );
    fx.cleanup().await;
}

// Value: protects=a server whose name, address and header are long is saved and
// offered to runs; fails_when=an index holds one of them, which Postgres
// refuses past 2,704 bytes; seam=the live table.
#[tokio::test]
async fn long_names_addresses_and_headers_are_saved_and_offered() {
    let fx = Fixture::setup().await;
    fx.seed_secret("docs-tok", Kind::CustomSecret, r#"{"token":"docs"}"#)
        .await;
    // Noise, since a repeated letter would compress to fit an index row.
    let noise: String = (0..6_000_u32)
        .map(|at| char::from(b'a' + u8::try_from((at * at + at / 7) % 26).unwrap_or(0)))
        .collect();
    let address = format!("https://docs.example.com/{noise}");
    let mut long = sample_server("long-docs", Some("docs-tok"));
    long.display_name.clone_from(&noise);
    long.endpoint_url = McpEndpointUrl::parse(&address).expect("address");
    long.auth_kind = AuthKind::HeaderSecret;
    long.auth_header = Some(format!("x-{noise}"));

    let created = fx
        .servers
        .create(&fx.workspace, long, NOW)
        .await
        .expect("a long server is saved");

    assert_eq!(created.display_name, noise);
    let offered = fx
        .servers
        .list_enabled(&fx.workspace)
        .await
        .expect("the servers a run is offered");
    assert_eq!(
        offered
            .iter()
            .map(|server| server.endpoint_url.as_str())
            .collect::<Vec<_>>(),
        [address.as_str()]
    );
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
    let provider = publish_app(&TestDatabase::shared(), app_entry("amber-otter-mcp")).await;
    let err = fx
        .servers
        .refresh_hosted(&fx.workspace, provider, NOW)
        .await
        .expect_err("hosted refresh without OAuth app must fail");
    assert_eq!(err.code(), error_code::MCP_PROBE_FAILED);

    let mismatched = EnabledMcpServer {
        provider: Some(provider),
        slug: "misdirected".to_owned(),
        display_name: "Misdirected".to_owned(),
        endpoint_url: "https://evil.example/mcp".to_owned(),
        auth_kind: AuthKind::BearerSecret,
        secret_name: Some(provider.id().to_owned()),
        auth_header: None,
    };
    let unrenewable = EnabledMcpServer {
        slug: "unrenewable".to_owned(),
        endpoint_url: provider.mcp_resource().expect("a server").to_owned(),
        ..mismatched.clone()
    };
    let capture = Capture::install();
    assert_eq!(
        fx.servers
            .prepare_enabled(&fx.workspace, vec![mismatched, unrenewable])
            .await
            .len(),
        0
    );
    let withheld: Vec<String> = capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some("mcp_server_connect_failed"))
        .filter_map(|event| event.field("slug").map(str::to_owned))
        .collect();
    assert_eq!(withheld, ["unrenewable"]);
    drop(capture);
    fx.cleanup().await;
}

/// Every app has a row, and only one reached over a server may sign in to one.
/// A server row naming another app's grant, written past the checks that refuse
/// it, is offered to no run.
#[tokio::test]
async fn a_grant_that_belongs_to_no_server_is_offered_to_none() {
    let fx = Fixture::setup().await;
    fx.seed_secret(
        "github",
        Kind::Connection,
        r#"{"integration":"github","installation_id":"7"}"#,
    )
    .await;
    fx.servers
        .create(&fx.workspace, sample_server("open", None), NOW)
        .await
        .expect("a server that needs no credential");
    let mut connection = fx.database.acquire().await.expect("pooled conn");
    sqlx::query(
        "INSERT INTO connector.mcp_servers \
           (id, workspace_id, name, display_name, endpoint_url, auth_kind, secret_name, \
            enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'borrowed', 'Borrowed', 'https://mcp.example.com/mcp', \
                 'bearer_secret', 'github', true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint_id())
    .bind(&fx.workspace)
    .execute(&mut *connection)
    .await
    .expect("the server row inserts");

    let offered = McpServers::list_enabled_on(&mut connection, &fx.workspace)
        .await
        .expect("the enabled servers read");
    let offered: Vec<&str> = offered.iter().map(|server| server.slug.as_str()).collect();
    assert_eq!(offered, ["open"]);
    drop(connection);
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
