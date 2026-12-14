//! Hosted MCP round-trip cases: connect, refresh rotation, disconnect, and isolation.

use super::cases::{connect_provider, field_of, reconnect_provider};
use super::*;
use afd_connector::mcp::{AuthKind, McpEndpointUrl, McpServerPatch, McpSlug, NewMcpServer};

#[tokio::test]
async fn hosted_connections_seal_rotate_and_disconnect_in_the_workspace() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    for provider in [Provider::NotionMcp, Provider::SentryMcp] {
        verify_hosted_lifecycle(&round, &vendor, provider).await;
    }
    round.drop_private().await;
}

async fn verify_hosted_lifecycle(round: &Round, vendor: &FakeAtlassian, provider: Provider) {
    connect_hosted(round, provider).await;
    let servers = round.connectors.mcp();
    let rows = servers
        .list(&round.workspace)
        .await
        .expect("read MCP connections");
    assert_eq!(rows.len(), 1);
    let server = rows.first().expect("hosted server");
    assert!(server.enabled);
    assert_hosted_mutations_refused(&servers, &round.workspace, server).await;
    assert_eq!(
        server.endpoint_url.as_str(),
        provider.mcp_resource().expect("hosted endpoint")
    );
    verify_hosted_refresh(round, vendor, provider).await;
    verify_hosted_toggle_and_reconnect(round, provider, server).await;
    let refreshes_before_disconnect = vendor.refreshes();
    round
        .connectors
        .forget(&round.workspace, provider)
        .await
        .expect("disconnect");
    let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
    let missing = servers
        .refresh_credential(&round.workspace, Some(provider.grant_key()), later)
        .await
        .expect_err("a disconnected grant cannot refresh");
    assert_eq!(missing.code(), af_core::error_code::MCP_SECRET_NOT_FOUND);
    assert_eq!(vendor.refreshes(), refreshes_before_disconnect);
    assert_eq!(servers.list(&round.workspace).await.expect("list").len(), 0);
    assert!(
        round
            .vault
            .find(&round.workspace, provider.grant_key())
            .await
            .expect("check vault")
            .is_none()
    );
}

async fn set_hosted_enabled(
    servers: &afd_connector::mcp::McpServers,
    workspace: &Uuid7,
    server_id: &Uuid7,
    enabled: bool,
    expected_version: i64,
) -> afd_connector::mcp::McpServerRecord {
    servers
        .update(
            workspace,
            server_id,
            McpServerPatch {
                enabled: Some(enabled),
                expected_version: Some(expected_version),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("toggle hosted MCP server enabled flag")
}

async fn verify_hosted_toggle_and_reconnect(
    round: &Round,
    provider: Provider,
    server: &afd_connector::mcp::McpServerRecord,
) {
    let servers = round.connectors.mcp();
    let disabled = set_hosted_enabled(
        &servers,
        &round.workspace,
        &server.id,
        false,
        server.resource_version,
    )
    .await;
    assert!(!disabled.enabled);
    assert_eq!(
        servers
            .list_enabled(&round.workspace)
            .await
            .expect("list enabled after disable")
            .len(),
        0
    );
    reconnect_provider(round, provider, None).await;
    let reconnected = servers
        .get(&round.workspace, &server.id)
        .await
        .expect("read hosted server after reconnect");
    assert!(!reconnected.enabled);
    assert!(reconnected.resource_version > disabled.resource_version);
    let reenabled = set_hosted_enabled(
        &servers,
        &round.workspace,
        &server.id,
        true,
        reconnected.resource_version,
    )
    .await;
    assert!(reenabled.enabled);
    assert_eq!(
        servers
            .list_enabled(&round.workspace)
            .await
            .expect("list enabled after re-enable")
            .len(),
        1
    );
}

async fn assert_hosted_mutations_refused(
    servers: &afd_connector::mcp::McpServers,
    workspace: &Uuid7,
    server: &afd_connector::mcp::McpServerRecord,
) {
    let detach = McpServerPatch {
        auth_kind: Some(AuthKind::None),
        secret_name: Some(None),
        expected_version: Some(server.resource_version),
        ..McpServerPatch::default()
    };
    let refused = servers
        .update(workspace, &server.id, detach, NOW)
        .await
        .expect_err("generic settings cannot detach a hosted grant");
    assert_eq!(refused.code(), af_core::error_code::INVALID_REQUEST);
    assert_eq!(
        servers
            .get(workspace, &server.id)
            .await
            .expect("read after refused edit"),
        *server
    );
    let refusal = servers
        .delete(workspace, &server.id)
        .await
        .expect_err("disconnect hosted providers through Connected apps");
    assert_eq!(refusal.code(), af_core::error_code::INVALID_REQUEST);
}

async fn verify_hosted_refresh(round: &Round, vendor: &FakeAtlassian, provider: Provider) {
    let servers = round.connectors.mcp();
    let count = vendor.refreshes();
    servers
        .refresh_credential(&round.workspace, Some(provider.grant_key()), NOW)
        .await
        .expect("fresh token");
    assert_eq!(vendor.refreshes(), count);
    let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
    let refresh =
        || servers.refresh_credential(&round.workspace, Some(provider.grant_key()), later);
    let (first, second) = tokio::join!(refresh(), refresh());
    first.expect("first caller resumes");
    second.expect("second caller resumes");
    assert_eq!(
        vendor.refreshes(),
        count + 1,
        "one exchange for the expired workspace grant"
    );
    let bytes = round
        .vault
        .find(&round.workspace, provider.grant_key())
        .await
        .expect("read vault")
        .expect("sealed grant");
    let grant: serde_json::Value = serde_json::from_slice(bytes.expose()).expect("grant");
    assert_hosted_vault_clean(round, provider, &grant, later).await;
}

async fn assert_hosted_vault_clean(
    round: &Round,
    provider: Provider,
    grant: &serde_json::Value,
    later: Timestamp,
) {
    assert!(
        grant.get("integration").is_none() && grant.get("resource").is_none(),
        "hosted MCP vault payloads must exclude public routing metadata: {grant}"
    );
    assert!(
        round
            .grants()
            .connection(&round.workspace, provider)
            .await
            .expect("hosted MCP connection reads")
            .is_some()
    );
    assert_eq!(
        grant
            .get("refresh_token")
            .and_then(serde_json::Value::as_str),
        Some(vendor::REFRESH_TOKEN)
    );
    assert!(
        grant
            .get("expires_at_ms")
            .and_then(serde_json::Value::as_i64)
            .expect("expiry")
            > later.as_millisecond()
    );
}

async fn connect_hosted(round: &Round, provider: Provider) {
    let url = connect_provider(round, provider, None).await;
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "code_challenge_method" && value == "S256")
    );
    assert!(
        url.query_pairs().any(
            |(key, value)| key == "resource" && Some(value.as_ref()) == provider.mcp_resource()
        )
    );
}

#[tokio::test]
async fn failed_hosted_refresh_preserves_the_grant_and_success_can_reuse_the_refresh_token() {
    const REPLIES: &[(&str, &str)] = &[
        ("400 Bad Request", r#"{"error":"invalid_grant"}"#),
        ("200 OK", "invalid JSON"),
        ("200 OK", r#"{"expires_in":3600}"#),
        (
            "200 OK",
            r#"{"access_token":"renewed-access","token_type":"Bearer","expires_in":3600}"#,
        ),
    ];
    let vendor =
        FakeAtlassian::with_refresh_replies(vendor::ACCESS_TOKEN.to_owned(), REPLIES).await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let provider = Provider::NotionMcp;
    connect_hosted(&round, provider).await;
    let read_grant = async || {
        let bytes = round
            .vault
            .find(&round.workspace, provider.grant_key())
            .await
            .expect("read vault")
            .expect("sealed grant");
        serde_json::from_slice::<serde_json::Value>(bytes.expose()).expect("grant JSON")
    };
    let original = read_grant().await;
    let servers = round.connectors.mcp();
    let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
    let refresh =
        || servers.refresh_credential(&round.workspace, Some(provider.grant_key()), later);
    for _response in REPLIES.iter().take(3) {
        let error = refresh().await.expect_err("unusable exchange");
        assert_eq!(error.code(), af_core::error_code::MCP_PROBE_FAILED);
        assert_eq!(read_grant().await, original);
    }
    refresh()
        .await
        .expect("valid access token without a replacement refresh token");
    let renewed = read_grant().await;
    assert_eq!(field_of(&renewed, "access_token"), Some("renewed-access"));
    assert_eq!(
        field_of(&renewed, "refresh_token"),
        Some(vendor::REFRESH_TOKEN)
    );
    assert_eq!(vendor.refreshes(), REPLIES.len());
    round.drop_private().await;
}

#[tokio::test]
async fn a_hosted_refresh_failure_only_withholds_that_server_from_the_fleet() {
    let vendor = FakeAtlassian::with_refresh_replies(
        vendor::ACCESS_TOKEN.to_owned(),
        &[
            ("503 Service Unavailable", "{}"),
            (
                "200 OK",
                r#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#,
            ),
        ],
    )
    .await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let notion_slug = enable_hosted_and_docs(&round).await;
    let servers = round.connectors.mcp();
    let ready_slugs = async || {
        let ready = servers
            .list_enabled(&round.workspace)
            .await
            .expect("fleet policy inputs");
        let mut slugs: Vec<_> = ready.into_iter().map(|server| server.slug).collect();
        slugs.sort();
        slugs
    };
    assert_eq!(ready_slugs().await, ["docs"]);
    assert_eq!(ready_slugs().await, ["docs", notion_slug.as_str()]);
    assert_eq!(vendor.refreshes(), 2);
    round.drop_private().await;
}

async fn enable_hosted_and_docs(round: &Round) -> String {
    connect_hosted(round, Provider::NotionMcp).await;
    let servers = round.connectors.mcp();
    let mut existing = servers
        .list(&round.workspace)
        .await
        .expect("list hosted connection");
    let notion = existing.pop().expect("new Notion server");
    assert!(
        notion.enabled,
        "hosted MCP servers must start enabled for workspace fleets on connect"
    );
    servers
        .create(
            &round.workspace,
            NewMcpServer {
                slug: McpSlug::parse("docs").expect("slug"),
                display_name: "Docs".to_owned(),
                endpoint_url: McpEndpointUrl::parse("https://docs.example.com/mcp")
                    .expect("endpoint"),
                auth_kind: AuthKind::None,
                auth_header: None,
                secret_name: None,
                enabled: true,
            },
            NOW,
        )
        .await
        .expect("register independent docs server");
    notion.slug
}
