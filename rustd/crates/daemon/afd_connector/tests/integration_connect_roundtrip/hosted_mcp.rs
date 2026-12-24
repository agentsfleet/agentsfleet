//! A published app's round trip: list, connect, refresh, reconnect and
//! disconnect, with nothing but its row to say it exists.

use super::cases::{field_of, reconnect_provider};
use super::listed::card;
use super::*;
use afd_connector::mcp::{AuthKind, McpServerPatch};
use afd_connector::registry::test_apps::{app_entry, publish_app, with};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64URL;
use serde_json::{Value, json};

/// This deployment's client, where the vendor issued it a secret.
pub(super) const HOSTED_APP_BAG: &[u8] =
    br#"{"client_id":"hosted-client","client_secret":"hosted-secret"}"#;

/// This deployment's client, where the vendor takes only public ones.
const PUBLIC_APP_BAG: &[u8] = br#"{"client_id":"hosted-client"}"#;

/// Three apps no build of the daemon has heard of, one per way a client signs
/// in to a token endpoint.
fn unheard_of_apps() -> [(&'static str, Value); 3] {
    let basic = json!({"client_auth": "client_secret_basic", "send_resource": false});
    [
        ("quartz-lantern-mcp", json!({})),
        ("basalt-otter-mcp", basic),
        ("cobalt-finch-mcp", json!({"client_auth": "none"})),
    ]
}

#[tokio::test]
async fn an_app_is_served_from_its_row_alone() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    for (id, changes) in unheard_of_apps() {
        let entry = with(app_entry(id), &changes);
        assert!(card(&round, id).await.is_none());
        let resolved = round.connectors.mcp().resolve(id).await;
        assert_eq!(resolved.expect("resolve"), None);

        let provider = publish_app(&round.lane, entry.clone()).await;
        let resolved = round.connectors.mcp().resolve(id).await;
        assert_eq!(resolved.expect("resolve"), Some(provider));
        let row = card(&round, id).await.expect("a published app lists");
        assert!(!row.configured && !row.connected);

        verify_hosted_lifecycle(&round, &vendor, provider, &entry).await;
        let row = card(&round, id).await.expect("it can be connected again");
        assert!(row.configured && !row.connected);
        assert_token_requests(&vendor, &entry).await;
    }
    round.drop_private().await;
}

fn flag(entry: &Value, name: &str) -> bool {
    entry.get(name).and_then(Value::as_bool) == Some(true)
}

/// Every call the token endpoint got presents the client the entry's own way.
async fn assert_token_requests(vendor: &FakeAtlassian, entry: &Value) {
    let requests = std::mem::take(&mut *vendor.requests.lock().await);
    assert_eq!(requests.len(), 4, "code, refresh, reconnect, fleet refresh");
    let auth = field_of(entry, "client_auth").expect("client_auth");
    for request in requests {
        let form = |key| vendor::form_field(&request, key);
        assert_eq!(
            form("code_verifier").is_some(),
            form("grant_type").as_deref() == Some("authorization_code")
        );
        assert_eq!(form("resource").is_some(), flag(entry, "send_resource"));
        assert_eq!(form("client_id").is_some(), auth != "client_secret_basic");
        assert_eq!(
            form("client_secret").is_some(),
            auth == "client_secret_post"
        );
        assert_eq!(
            request.to_lowercase().contains("authorization: basic "),
            auth == "client_secret_basic"
        );
    }
}

async fn verify_hosted_lifecycle(
    round: &Round,
    vendor: &FakeAtlassian,
    provider: Provider,
    entry: &Value,
) {
    let public = field_of(entry, "client_auth") == Some("none");
    let bag = if public {
        PUBLIC_APP_BAG
    } else {
        HOSTED_APP_BAG
    };
    let consent = connect_hosted(round, provider, bag).await;
    assert_proof_opens_challenge(vendor, &consent).await;
    let named = consent.query_pairs().find(|(key, _)| key == "resource");
    assert_eq!(
        named.map(|(_, value)| value.into_owned()).as_deref(),
        provider
            .mcp_resource()
            .filter(|_| flag(entry, "send_resource"))
    );
    let row = card(round, provider.id()).await.expect("it lists");
    assert!(row.configured && row.connected);
    let servers = round.connectors.mcp();
    let rows = servers
        .list(&round.workspace)
        .await
        .expect("read MCP connections");
    assert_eq!(rows.len(), 1);
    let server = rows.first().expect("hosted server");
    assert!(server.enabled, "a new connection is open to fleets at once");
    assert_hosted_mutations_refused(&servers, &round.workspace, server).await;
    assert_eq!(
        server.endpoint_url.as_str(),
        provider.mcp_resource().expect("hosted endpoint")
    );
    verify_hosted_refresh(round, vendor, provider).await;
    verify_hosted_toggle_and_reconnect(round, provider, server).await;
    verify_hosted_disconnect(round, vendor, provider).await;
}

async fn verify_hosted_disconnect(round: &Round, vendor: &FakeAtlassian, provider: Provider) {
    let servers = round.connectors.mcp();
    let refreshes_before_disconnect = vendor.refreshes();
    round
        .connectors
        .forget(&round.workspace, provider)
        .await
        .expect("disconnect");
    let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
    let missing = servers
        .refresh_hosted(&round.workspace, provider, later)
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

/// The code was redeemed with the proof its consent address was challenged by.
async fn assert_proof_opens_challenge(vendor: &FakeAtlassian, consent: &url::Url) {
    let requests = vendor.requests.lock().await;
    let redeemed = requests.last().expect("a token call");
    let proof = vendor::form_field(redeemed, "code_verifier").expect("a proof");
    let challenge = BASE64URL.encode(af_crypto::digest::sha256(proof.as_bytes()));
    assert_eq!(
        parameter(consent.as_str(), "code_challenge"),
        Some(challenge)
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
        .refresh_hosted(&round.workspace, provider, NOW)
        .await
        .expect("fresh token");
    assert_eq!(vendor.refreshes(), count);
    let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
    let refresh = || servers.refresh_hosted(&round.workspace, provider, later);
    let other = round.connectors.mcp();
    let (first, second) = tokio::join!(
        refresh(),
        other.refresh_hosted(&round.workspace, provider, later)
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
    let grant: Value = serde_json::from_slice(bytes.expose()).expect("grant");
    assert_hosted_vault_clean(round, provider, &grant, later).await;
}

async fn assert_hosted_vault_clean(
    round: &Round,
    provider: Provider,
    grant: &Value,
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
        field_of(grant, "refresh_token"),
        Some(vendor::REFRESH_TOKEN)
    );
    assert!(
        grant
            .get("expires_at_ms")
            .and_then(Value::as_i64)
            .expect("expiry")
            > later.as_millisecond()
    );
}

/// Connects `provider` with the client in `bag`, answering the consent URL.
pub(super) async fn connect_hosted(round: &Round, provider: Provider, bag: &[u8]) -> url::Url {
    round
        .seal_into(&round.admin, &provider.app_key(), bag)
        .await;
    let url = reconnect_provider(round, provider, None).await;
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "code_challenge_method" && value == "S256")
    );
    url
}
