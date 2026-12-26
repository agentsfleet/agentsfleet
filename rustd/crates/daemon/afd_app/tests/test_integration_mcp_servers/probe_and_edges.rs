//! Probe failure, stale-probe, credential-removal, and store edge proofs.
use std::sync::Arc;

use af_core::error_code;
use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use afd_app::mcp::{AuthKind, EnabledMcpServer, McpEndpointUrl, McpServerPatch, McpServers};
use afd_app::registry::test_apps::{app_entry, publish_app};
use afd_db::test_util::{TestDatabase, mint_id};
use afd_vault::Kind;

use super::fixture::{Fixture, NOW, StubProbe, sample_server};

#[tokio::test]
async fn test_integration_mcp_probe_upstream_failure() {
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
    fx.probe.set_fail(true);

    let err = fx
        .servers
        .probe(&fx.tenant, &created.id, NOW)
        .await
        .expect_err("failing upstream returns UZ-MCP-005");
    assert_eq!(err.code(), error_code::MCP_PROBE_FAILED);

    let refreshed = fx.servers.get(&fx.tenant, &created.id).await.expect("get");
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
        .create(&fx.tenant, long, NOW)
        .await
        .expect("a long server is saved");

    assert_eq!(created.display_name, noise);
    let offered = fx
        .servers
        .list_enabled(&fx.tenant)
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
    let original = fx
        .servers
        .create(
            &fx.tenant,
            sample_server("tracker", Some("sntry_live_token")),
            NOW,
        )
        .await
        .expect("create server");
    let renamed = fx
        .servers
        .update(
            &fx.tenant,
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
            .get(&fx.tenant, &renamed.id)
            .await
            .expect("read server"),
        renamed
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn a_server_with_an_incomplete_or_removed_credential_cannot_probe() {
    let fx = Fixture::setup().await;
    let server = fx
        .servers
        .create(
            &fx.tenant,
            sample_server("tracker", Some("sntry_live_token")),
            NOW,
        )
        .await
        .expect("create server with inline token");
    let key = server.secret_name.clone().expect("inline mcp token key");
    // Corrupt the stored tenant secret directly in Postgres to simulate a missing token field.
    let kek = af_crypto::secret::Kek::from_hex(
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    )
    .expect("kek");
    let sealed = af_crypto::envelope::Sealer::new()
        .seal(
            &kek,
            &af_crypto::aad::Aad::tenant_secret_current(fx.tenant.as_str(), &key),
            br#"{"headers":{"X-Other":"v"}}"#,
        )
        .expect("seal malformed token payload");
    sqlx::query(
        "UPDATE vault.tenant_secrets \
         SET dek_ciphertext = $3, dek_nonce = $4, dek_tag = $5, \
             secret_nonce = $6, secret_ciphertext = $7, secret_tag = $8 \
         WHERE tenant_id = $1 AND key_name = $2",
    )
    .bind(&fx.tenant)
    .bind(&key)
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .execute(&mut *fx.database.acquire().await.expect("conn"))
    .await
    .expect("overwrite malformed token row");
    let probe = || fx.servers.probe(&fx.tenant, &server.id, NOW);
    let absent_token = probe().await.expect_err("credential has no token");
    assert_eq!(absent_token.code(), error_code::MCP_PROBE_FAILED);
    fx.vault
        .tenant_delete(&fx.tenant, &key)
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
            .list(&fx.tenant)
            .await
            .expect("list via production constructor")
            .len(),
        1
    );
    fx.cleanup().await;
}

#[tokio::test]
async fn test_integration_mcp_hosted_refresh_and_destination_guard() {
    let fx = Fixture::setup().await;
    let provider = publish_app(&TestDatabase::shared(), app_entry("amber-otter-mcp")).await;
    let err = fx
        .servers
        .refresh_hosted(&fx.tenant, provider, NOW)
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
            .prepare_enabled(&fx.tenant, vec![mismatched, unrenewable])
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
    fx.seed_tenant_secret(
        "github",
        Kind::Connection,
        r#"{"app":"github","installation_id":"7"}"#,
    )
    .await;
    fx.servers
        .create(&fx.tenant, sample_server("open", None), NOW)
        .await
        .expect("a server that needs no credential");
    let mut connection = fx.database.acquire().await.expect("pooled conn");
    sqlx::query(
        "INSERT INTO app.mcp_servers \
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, \
            enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'borrowed', 'Borrowed', 'https://mcp.example.com/mcp', \
                 'bearer_secret', 'github', true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint_id())
    .bind(&fx.tenant)
    .execute(&mut *connection)
    .await
    .expect("the server row inserts");

    let offered = McpServers::list_enabled_on(&mut connection, &fx.tenant)
        .await
        .expect("the enabled servers read");
    let offered: Vec<&str> = offered.iter().map(|server| server.slug.as_str()).collect();
    assert_eq!(offered, ["open"]);
    drop(connection);
    fx.cleanup().await;
}

#[tokio::test]
async fn test_integration_mcp_anon_probe_and_jira_forget_cleanup() {
    let fx = Fixture::setup().await;
    let mut anon = fx
        .servers
        .create(&fx.tenant, sample_server("anon-mcp", None), NOW)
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

    let grants = afd_app::Grants::new(fx.vault.clone(), fx.database.clone(), Entropy::new());
    fx.seed_tenant_secret(
        "jira-webhook-secret",
        Kind::WebhookSecret,
        r#"{"webhook_secret":"whsec"}"#,
    )
    .await;
    let _ = grants
        .forget(&fx.tenant, afd_app::Provider::Jira)
        .await
        .expect("forget Jira removes webhook secret");
    fx.cleanup().await;
}
