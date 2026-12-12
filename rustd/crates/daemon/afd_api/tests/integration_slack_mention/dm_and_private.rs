//! Integration proofs for Slack private channels (`groups:history`) and direct
//! messages (`message.im` on `D...`) (`M269_002` §3 Dimensions 3.1 and 3.2).

#![cfg(feature = "test-util")]

use serde_json::json;

use super::*;

const PRIVATE_CHANNEL: &str = "G0PRIVATE01";
const DM_CHANNEL: &str = "D0DIRECT001";

/// Dimension 3.1: Slack private-channel mention (`G...`) re-reads thread
/// history and admits a turn whose reply destination points back to that
/// private channel thread.
#[tokio::test]
async fn integration_slack_private_channel_thread_reply() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture
        .fleet(
            &document("private-helper", PRIVATE_CHANNEL, Some("read")),
            FleetStatus::Active.as_str(),
        )
        .await;
    let thread_history = json!({
        "ok": true,
        "has_more": false,
        "messages": [
            { "ts": THREAD_TS, "user": PERSON, "text": "private incident started" },
            { "ts": "1700000000.000150", "user": PERSON, "text": "rollback pending" }
        ]
    })
    .to_string();
    fixture.slack.answer(THREAD_TS, 200, &thread_history);

    let body = json!({
        "type": "event_callback",
        "team_id": fixture.team,
        "event_id": "EvPrivate01",
        "event": {
            "type": "app_mention",
            "user": PERSON,
            "text": format!("<@{BOT_USER}> summarize the thread"),
            "ts": MENTION_TS,
            "thread_ts": THREAD_TS,
            "channel": PRIVATE_CHANNEL
        }
    })
    .to_string();

    let router = fixture.router();
    let response = deliver(&router, &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let doc = json_body(response).await;
    assert!(doc.get("turn_id").is_some(), "{doc}");

    let turn = fixture
        .turn(&key(&fixture.team, "EvPrivate01"))
        .await
        .expect("private-channel mention admitted");
    assert_eq!(turn.reply_provider.as_deref(), Some("slack"));
    let reply = Thread::parse(turn.reply_address.as_deref().expect("reply address"))
        .expect("valid slack thread");
    assert_eq!(reply.channel_id, PRIVATE_CHANNEL);
    assert_eq!(reply.thread_ts, THREAD_TS);
    assert!(
        turn.request_json.contains("private incident started"),
        "thread context from private channel must be included: {}",
        turn.request_json
    );

    fixture.cleanup().await;
}

/// Dimension 3.2: Slack direct message (`message.im` on `D...`) wakes the
/// workspace's active fleet and sets the reply destination back to that DM.
#[tokio::test]
async fn integration_slack_dm_roundtrip() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture
        .fleet(
            &document("dm-assistant", CHANNEL, Some("read")),
            FleetStatus::Active.as_str(),
        )
        .await;

    let body = json!({
        "type": "event_callback",
        "team_id": fixture.team,
        "event_id": "EvDirectMsg01",
        "event": {
            "type": "message",
            "channel_type": "im",
            "user": PERSON,
            "text": "check production error rate",
            "ts": MENTION_TS,
            "channel": DM_CHANNEL
        }
    })
    .to_string();

    let router = fixture.router();
    let response = deliver(&router, &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let doc = json_body(response).await;
    assert!(doc.get("turn_id").is_some(), "{doc}");

    let turn = fixture
        .turn(&key(&fixture.team, "EvDirectMsg01"))
        .await
        .expect("DM turn admitted");
    assert_eq!(turn.reply_provider.as_deref(), Some("slack"));
    let reply = Thread::parse(turn.reply_address.as_deref().expect("reply address"))
        .expect("valid DM thread");
    assert_eq!(reply.channel_id, DM_CHANNEL);
    assert_eq!(reply.thread_ts, MENTION_TS);

    fixture.cleanup().await;
}

/// Direct message in a workspace with zero active fleets drops cleanly without
/// attempting an ephemeral channel hint.
#[tokio::test]
async fn integration_slack_dm_unconfigured_skips_channel_hint() {
    let fixture = Fixture::create().await;
    fixture.seed().await;

    let body = json!({
        "type": "event_callback",
        "team_id": fixture.team,
        "event_id": "EvDirectMsgEmpty01",
        "event": {
            "type": "message",
            "channel_type": "im",
            "user": PERSON,
            "text": "hello empty workspace",
            "ts": MENTION_TS,
            "channel": DM_CHANNEL
        }
    })
    .to_string();

    let router = fixture.router();
    let response = deliver(&router, &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let doc = json_body(response).await;
    assert_eq!(
        doc.get("ignored").and_then(Value::as_str),
        Some("channel_not_configured"),
        "{doc}"
    );
    assert_eq!(fixture.turns().await, 0);

    fixture.cleanup().await;
}
