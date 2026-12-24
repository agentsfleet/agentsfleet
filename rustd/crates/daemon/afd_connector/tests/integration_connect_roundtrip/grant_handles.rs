//! Batch `connections` listing and `grant_handle` / `bot_identity` shape guards.

use super::*;
use afd_connector::grant::{Grant, Install, InstallClaim};
use serde_json::{Map, Value, json};

fn json_map(value: Value) -> Map<String, Value> {
    serde_json::from_value(value).expect("JSON object fixture")
}

#[tokio::test]
async fn connections_lists_hosted_mcp_and_brokered_grants_in_one_batch() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let grants = round.grants();
    let mcp = Grant {
        external_person_id: None,
        handle: json_map(json!({"access_token": "tok-mcp"})),
        install: None,
    };
    grants
        .land(
            &round.workspace,
            Provider::parse("notion-mcp").expect("bootstrap profile"),
            &mcp,
            NOW,
        )
        .await
        .expect("hosted MCP lands");
    let linear = Grant {
        external_person_id: None,
        handle: json_map(json!({"integration": "linear", "refresh_token": "rt"})),
        install: Some(Install {
            external_account_id: format!("lin-{}", round.workspace),
            claim: InstallClaim::Repoint,
            metadata: json_map(json!({"label": "Acme Linear"})),
        }),
    };
    grants
        .land(&round.workspace, Provider::Linear, &linear, NOW)
        .await
        .expect("Linear grant lands");

    let listed = grants
        .connections(&round.workspace)
        .await
        .expect("connections list");
    assert_eq!(
        listed
            .get(&Provider::parse("notion-mcp").expect("bootstrap profile"))
            .map(|c| c.label.as_deref()),
        Some(None)
    );
    assert_eq!(
        listed
            .get(&Provider::Linear)
            .and_then(|c| c.label.as_deref()),
        Some("Acme Linear")
    );
    let mcp_handle = grants
        .grant_handle(
            &round.workspace,
            Provider::parse("notion-mcp").expect("bootstrap profile"),
        )
        .await
        .expect("MCP grant_handle reads");
    assert!(mcp_handle.is_some());

    let pushover = Grant {
        external_person_id: None,
        handle: json_map(json!({"integration": "pushover", "user_key": "uKey001"})),
        install: None,
    };
    grants
        .land(&round.workspace, Provider::Pushover, &pushover, NOW)
        .await
        .expect("pushover grant lands");
    assert!(
        grants
            .connection(&round.workspace, Provider::Pushover)
            .await
            .expect("pushover connection reads")
            .is_some()
    );
    let zoho = Grant {
        external_person_id: None,
        handle: json_map(
            json!({"integration": "zoho", "bot_token": "z-bot", "bot_user_id": "u-z"}),
        ),
        install: None,
    };
    grants
        .land(&round.workspace, Provider::Zoho, &zoho, NOW)
        .await
        .expect("zoho grant lands");
    let bot = grants
        .bot_identity(&round.workspace, Provider::Zoho)
        .await
        .expect("bot_identity reads")
        .expect("zoho bot identity present");
    assert_eq!(bot.user_id.as_deref(), Some("u-z"));
    round.cleanup().await;
}

#[tokio::test]
async fn grant_handle_rejects_malformed_and_mismatched_brokered_shapes() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let grants = round.grants();
    round.seal_into(&round.workspace, "jira", b"not json").await;
    assert!(
        grants
            .grant_handle(&round.workspace, Provider::Jira)
            .await
            .expect("ok")
            .is_none()
    );
    round.seal_into(&round.workspace, "linear", b"[]").await;
    assert!(
        grants
            .grant_handle(&round.workspace, Provider::Linear)
            .await
            .expect("ok")
            .is_none()
    );
    round
        .seal_into(&round.workspace, "zoho", br#"{"integration":"jira"}"#)
        .await;
    assert!(
        grants
            .grant_handle(&round.workspace, Provider::Zoho)
            .await
            .expect("ok")
            .is_none()
    );
    assert!(
        grants
            .bot_identity(&round.workspace, Provider::Zoho)
            .await
            .expect("ok")
            .is_none()
    );
    // A non-connection vault row under a connector key name is ignored by both
    // `landed_handle_with_install` and `bot_identity`.
    let slack_body = afd_vault::SecretBody::parse(
        &serde_json::value::RawValue::from_string(r#"{"token":"tok"}"#.to_owned()).expect("raw"),
        afd_vault::Kind::CustomSecret,
    )
    .expect("body");
    round
        .vault
        .create(
            &round.workspace,
            &SecretName::parse("slack").expect("name"),
            &slack_body,
            NOW,
        )
        .await
        .expect("seed non-connection slack row");
    let mut conn = round.database.acquire().await.expect("conn");
    afd_db::test_util::InstallSeed::new(
        "slack",
        &format!("T-NONCONN-{}", round.workspace),
        &round.workspace,
    )
    .metadata_json(r#"{"bot_user_id":"U1"}"#)
    .insert(&mut *conn)
    .await
    .expect("install seeds");
    drop(conn);
    assert!(
        grants
            .bot_identity(&round.workspace, Provider::Slack)
            .await
            .expect("ok")
            .is_none()
    );
    assert!(
        grants
            .grant_handle(&round.workspace, Provider::Slack)
            .await
            .expect("ok")
            .is_none()
    );
    round.cleanup().await;
}

#[tokio::test]
async fn grant_handle_requires_slack_token_and_install_row() {
    let vendor = FakeAtlassian::serving().await;
    let empty_round = Round::create(&vendor).await;
    empty_round
        .seal_into(&empty_round.workspace, "slack", b"{}")
        .await;
    assert!(
        empty_round
            .grants()
            .grant_handle(&empty_round.workspace, Provider::Slack)
            .await
            .expect("ok")
            .is_none()
    );
    empty_round.cleanup().await;

    let round = Round::create(&vendor).await;
    let grants = round.grants();
    round
        .seal_into(&round.workspace, "slack", br#"{"bot_token":"xoxb-live"}"#)
        .await;
    assert!(
        grants
            .grant_handle(&round.workspace, Provider::Slack)
            .await
            .expect("ok")
            .is_none()
    );
    let mut conn = round.database.acquire().await.expect("conn");
    let team_id = format!("T2-{}", round.workspace);
    afd_db::test_util::InstallSeed::new("slack", &team_id, &round.workspace)
        .metadata_json(r#"{"team_name":"Live Slack"}"#)
        .insert(&mut *conn)
        .await
        .expect("install seeds");
    drop(conn);
    let handle = grants
        .grant_handle(&round.workspace, Provider::Slack)
        .await
        .expect("ok")
        .expect("valid Slack handle");
    assert_eq!(handle.field("team_name"), Some("Live Slack"));
    round.cleanup().await;
}
