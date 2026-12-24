//! What the two grant readers answer for every shape a stored grant can take.
//!
//! Slack connections are backed by a `connector.installs` row (holding public
//! display and routing metadata) plus a `vault.secrets["slack"]` JSON object
//! holding only `bot_token`. Anything else stored under the grant's name — a
//! body that is not JSON, a stray secret with no install row, or an object
//! missing `bot_token` — is no connection and no bot.

use super::*;
use afd_connector::grant::{Grant, Install, InstallClaim};
use serde_json::{Map, Value, json};

/// The provider every case stores a grant for.
const PROVIDER: Provider = Provider::Slack;

/// Stores `body` as this round's workspace grant (optionally with an install
/// row carrying `metadata`) and reads it back both ways.
async fn read_back(
    body: &[u8],
    install_metadata: Option<Value>,
) -> (Option<Option<String>>, Option<(String, Option<String>)>) {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let name = SecretName::parse(PROVIDER.grant_key()).expect("the grant key parses");
    round.seal_into(&round.workspace, name.as_str(), body).await;
    if let Some(metadata) = install_metadata {
        let mut conn = round.database.acquire().await.expect("pooled connection");
        let team_id = format!("T-{}", round.workspace);
        let metadata_json = metadata.to_string();
        afd_db::test_util::InstallSeed::new(PROVIDER.id(), &team_id, &round.workspace)
            .metadata_json(&metadata_json)
            .insert(&mut *conn)
            .await
            .expect("install row inserts");
    }
    let grants = round.grants();
    let connected = grants
        .connection(&round.workspace, PROVIDER)
        .await
        .expect("the connection read runs")
        .map(|conn| conn.label);
    let bot = grants
        .bot_identity(&round.workspace, PROVIDER)
        .await
        .expect("the bot read runs")
        .map(|bot| (bot.token.expose().to_owned(), bot.user_id));
    round.cleanup().await;
    (connected, bot)
}

#[tokio::test]
async fn a_body_that_is_not_json_is_neither_a_connection_nor_a_bot() {
    assert_eq!(read_back(b"not json", Some(json!({}))).await, (None, None));
}

#[tokio::test]
async fn json_without_an_install_row_is_neither_a_connection_nor_a_bot() {
    let body = br#"{"bot_token":"xoxb-stray","label":"stray"}"#;
    assert_eq!(read_back(body, None).await, (None, None));
}

#[tokio::test]
async fn a_slack_handle_without_a_bot_token_is_neither_a_connection_nor_a_bot() {
    let body = br#"{"note":"missing token"}"#;
    assert_eq!(
        read_back(body, Some(json!({"team_name":"Acme"}))).await,
        (None, None)
    );
}

#[tokio::test]
async fn a_landed_slack_handle_reads_public_metadata_from_install_and_token_from_vault() {
    let body = br#"{"bot_token":"xoxb-1"}"#;
    let meta = json!({"team_name": "Acme", "bot_user_id": "U1"});
    let expected = Some(("xoxb-1".to_owned(), Some("U1".to_owned())));
    assert_eq!(
        read_back(body, Some(meta)).await,
        (Some(Some("Acme".to_owned())), expected)
    );
}

#[tokio::test]
async fn landed_slack_grant_keeps_public_metadata_out_of_vault_and_scrubber() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let mut handle = Map::new();
    handle.insert("bot_token".into(), json!("xoxb-secret-token-999"));
    let mut metadata = Map::new();
    metadata.insert("team_name".into(), json!("agentsfleet"));
    metadata.insert("bot_user_id".into(), json!("U0BOT123"));
    metadata.insert("scopes".into(), json!("chat:write"));
    let grant = Grant {
        external_person_id: None,
        handle,
        install: Some(Install {
            external_account_id: format!("T-{}", round.workspace),
            claim: InstallClaim::Repoint,
            metadata,
        }),
    };
    round
        .grants()
        .land(&round.workspace, PROVIDER, &grant, NOW)
        .await
        .expect("Slack grant lands");
    let raw = round
        .vault
        .find(&round.workspace, PROVIDER.grant_key())
        .await
        .expect("vault reads")
        .expect("vault holds Slack secret");
    let stored: Value = serde_json::from_slice(raw.expose()).expect("JSON object");
    assert_eq!(stored, json!({"bot_token": "xoxb-secret-token-999"}));

    let mut map = Map::new();
    map.insert(PROVIDER.grant_key().into(), stored);
    let scrub = af_secrets::Scrub::of_values(af_secrets::RunCredentials::of_map(&map).values())
        .expect("scrubber builds");
    assert_eq!(
        scrub.text("Reviewing agentsfleet/linkwarden#32 on slack with xoxb-secret-token-999"),
        "Reviewing agentsfleet/linkwarden#32 on slack with «secret:slack.bot_token»"
    );
    let conn = round
        .grants()
        .connection(&round.workspace, PROVIDER)
        .await
        .expect("connection reads")
        .expect("Slack is connected");
    assert_eq!(conn.label.as_deref(), Some("agentsfleet"));
    round.cleanup().await;
}

#[tokio::test]
async fn the_landed_webhook_key_takes_precedence_over_the_workspace_fallback() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let grants = round.grants();
    let workspace = &round.workspace;
    let provider = Provider::Jira;
    assert!(
        grants
            .workspace_webhook_secret(workspace, provider)
            .await
            .expect("empty workspace")
            .is_none()
    );
    round
        .seal_into(
            workspace,
            "jira-webhook-secret",
            br#"{"webhook_secret":"fallback"}"#,
        )
        .await;
    let fallback = grants
        .workspace_webhook_secret(workspace, provider)
        .await
        .expect("read fallback")
        .expect("fallback key");
    assert_eq!(fallback.expose(), b"fallback");
    sqlx::query(
        "UPDATE vault.secrets SET meta_kind = 'custom_secret' \
         WHERE workspace_id = $1 AND key_name = 'jira-webhook-secret'",
    )
    .bind(workspace)
    .execute(&mut *round.database.acquire().await.expect("conn"))
    .await
    .expect("reclassify kind");
    assert!(
        grants
            .workspace_webhook_secret(workspace, provider)
            .await
            .expect("wrong kind ignored")
            .is_none()
    );
    assert!(
        grants
            .workspace_webhook_secret(workspace, Provider::Zoho)
            .await
            .expect("zoho uses JWKS not shared secret")
            .is_none()
    );
    assert!(
        grants
            .workspace_webhook_secret(
                workspace,
                Provider::parse("notion-mcp").expect("bootstrap profile")
            )
            .await
            .expect("no webhook fallback")
            .is_none()
    );
    round.cleanup().await;
}

#[tokio::test]
async fn reconnecting_without_an_install_row_clears_stale_install_metadata() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let grants = round.grants();
    let initial = Grant {
        external_person_id: None,
        handle: serde_json::from_value(json!({"integration": "zoho", "refresh_token": "rt-1"}))
            .expect("object"),
        install: Some(Install {
            external_account_id: format!("org-{}", round.workspace),
            claim: InstallClaim::Repoint,
            metadata: serde_json::from_value(
                json!({"label": "Old DC", "api_domain": "https://desk.zoho.eu"}),
            )
            .expect("object"),
        }),
    };
    grants
        .land(&round.workspace, Provider::Zoho, &initial, NOW)
        .await
        .expect("initial Zoho grant lands");

    let reconnect = Grant {
        external_person_id: None,
        handle: serde_json::from_value(json!({
            "integration": "zoho",
            "refresh_token": "rt-2",
            "label": "New DC",
            "api_domain": "https://desk.zoho.com"
        }))
        .expect("object"),
        install: None,
    };
    grants
        .land(&round.workspace, Provider::Zoho, &reconnect, NOW)
        .await
        .expect("reconnect without install clears stale row");

    let handle = grants
        .grant_handle(&round.workspace, Provider::Zoho)
        .await
        .expect("grant handle reads")
        .expect("Zoho handle exists");
    assert_eq!(handle.field("org_id"), None);
    assert_eq!(handle.field("label"), Some("New DC"));
    assert_eq!(handle.field("api_domain"), Some("https://desk.zoho.com"));
    round.cleanup().await;
}
