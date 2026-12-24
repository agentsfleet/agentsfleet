//! Hosted MCP round-trip cases: connect, refresh rotation, disconnect, and isolation.

use super::cases::{connect_provider, reconnect_provider};
use super::*;
use afd_connector::mcp::{AuthKind, McpServerPatch};

/// Drive the deployment command against this test's private database.
async fn prime_catalogue(lane: &TestDatabase) {
    use af_core::env::{EnvSource as _, ProcessEnv};
    let suite = ProcessEnv
        .get("TEST_CATALOGUE_SUITE")
        .expect("catalogue test directory");
    let command = || {
        let mut bun = tokio::process::Command::new("bun");
        bun.current_dir(&suite)
            .arg("../connector-catalogue/command.ts")
            .env("DATABASE_URL", lane.url())
            .kill_on_drop(true);
        bun
    };
    let diff = command().arg("diff").output().await.expect("diff");
    assert!(diff.status.success());
    let report = String::from_utf8(diff.stdout).expect("diff report");
    let digest = report
        .lines()
        .find_map(|line| line.strip_prefix("CONNECTOR_APPROVAL="))
        .expect("digest");
    let applied = command()
        .arg("apply")
        .env("CONNECTOR_APPROVAL", digest)
        .status()
        .await
        .expect("apply");
    assert!(applied.success());
}

#[tokio::test]
async fn hosted_connections_seal_rotate_and_disconnect_in_the_workspace() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    prime_catalogue(&round.lane).await;
    let profiles: Vec<sqlx::types::Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT manifest || jsonb_build_object('id', provider)
         FROM connector.provider_versions JOIN connector.catalogue USING (provider, revision)",
    )
    .fetch_all(migrator.acquire().await.expect("db").as_mut())
    .await
    .expect("published profiles");
    assert_eq!(profiles.len(), 8);
    drop(migrator);
    let servers = round.connectors.mcp();
    for row in &profiles {
        let id = row["id"].as_str().expect("id");
        let provider = servers
            .resolve(id)
            .await
            .expect("resolve")
            .expect("published");
        assert_reserved_secret_name(&round, provider).await;
        verify_hosted_lifecycle(&round, &vendor, provider).await;
        let requests = std::mem::take(&mut *vendor.requests.lock().await);
        assert_eq!(
            requests.len(),
            4,
            "code, refresh, reconnect, fleet refresh for {id}"
        );
        for request in requests {
            let form = |key| vendor::form_field(&request, key);
            assert_eq!(
                form("code_verifier").is_some(),
                form("grant_type").as_deref() == Some("authorization_code")
            );
            assert_eq!(form("resource").is_some(), row["send_resource"] == true);
            assert_eq!(form("client_id").is_some(), id != "x-mcp");
            assert_eq!(
                form("client_secret").is_some(),
                !matches!(id, "x-mcp" | "buffer-mcp")
            );
            assert_eq!(
                request.to_lowercase().contains("authorization: basic "),
                id == "x-mcp"
            );
            assert!(!request.contains("private-pkce"));
        }
    }
    round.drop_private().await;
}

async fn assert_reserved_secret_name(round: &Round, provider: Provider) {
    let name = SecretName::parse(provider.grant_key()).expect("hosted key");
    let raw = serde_json::value::to_raw_value(&serde_json::json!({"token": "workspace-token"}))
        .expect("secret fixture");
    let body =
        afd_vault::SecretBody::parse(&raw, afd_vault::Kind::CustomSecret).expect("workspace token");
    let refused = round
        .vault
        .create(&round.workspace, &name, &body, NOW)
        .await
        .expect_err("published provider key is reserved even before sign-in");
    assert_eq!(refused.code(), af_core::error_code::SECRET_NAME_RESERVED);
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
    assert_eq!(
        server.enabled,
        matches!(provider.id(), "notion-mcp" | "sentry-mcp")
    );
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
    let other = round.connectors.mcp();
    let (first, second) = tokio::join!(
        refresh(),
        other.refresh_credential(&round.workspace, Some(provider.grant_key()), later)
    );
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

pub(super) async fn connect_hosted(round: &Round, provider: Provider) {
    let url = if provider.id() == "buffer-mcp" {
        round
            .seal_into(
                &round.admin,
                &provider.app_key(),
                br#"{"client_id":"public","pkce_secret":"private-pkce"}"#,
            )
            .await;
        reconnect_provider(round, provider, None).await
    } else {
        connect_provider(round, provider, None).await
    };
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "code_challenge_method" && value == "S256")
    );
    let resource = url
        .query_pairs()
        .find(|(key, _)| key == "resource")
        .map(|(_, v)| v);
    assert_eq!(
        resource.as_deref(),
        match provider.id() {
            "x-mcp" | "hubspot-mcp" => None,
            _ => provider.mcp_resource(),
        }
    );
}
