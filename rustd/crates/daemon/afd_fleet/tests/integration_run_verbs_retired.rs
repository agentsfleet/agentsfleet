//! Retired-connector refusal proof for `RunService::message`.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;

use af_wire::message_verb::MessageRequest;
use afd_connector::Provider;
use afd_connector::slack::ChannelTarget;
use afd_turns::{Producer, Reply};
use afd_vault::{Kind, SecretBody, SecretName};

use crate::integration_report_owes_destination::stage::stage;
use crate::report_seed::held;

const THREAD: &str = "C0FIXTURE/1700000000.000100";

/// A thread whose recorded connector no connector answers to is owed nothing:
/// the message is refused as having no channel, and the stale spelling is
/// logged once with the fleet and event it was found on.
#[tokio::test]
async fn test_a_retired_connector_owes_a_message_nowhere_and_is_logged() {
    let stage = stage().await;
    let reply = Reply::To {
        connector: Provider::Slack.id(),
        address: THREAD,
    };
    let turn = stage.admit(Producer::Webhook, "retired", reply).await;
    let (run_id, run) = stage.assign_next(stage.fixtures.enrolled_at()).await;
    let edited =
        sqlx::query("UPDATE loops.active_turns SET reply_provider = 'retired' WHERE id = $1")
            .bind(&turn)
            .execute(
                &mut *stage
                    .fixtures
                    .database
                    .acquire()
                    .await
                    .expect("a connection"),
            )
            .await
            .expect("the connector is edited out of band");
    assert_eq!(edited.rows_affected(), 1);

    let log = af_core::test_util::trace::Capture::install();
    let refused = stage
        .fixtures
        .plane()
        .message(
            &stage.runner,
            run_id,
            &MessageRequest {
                fencing_token: run.fence.as_u64(),
                item_id: Cow::Borrowed("0199a0b0-0000-7000-8000-0000000000aa"),
                call_number: 1,
                text: Cow::Borrowed("anyone there?"),
                channel: None,
            },
            None,
        )
        .await
        .err()
        .map(|error| error.code());
    let line = log.only("report_reply_provider_unknown");
    drop(log);

    assert_eq!(refused, Some(af_core::error_code::MESSAGE_NO_CHANNEL));
    assert_eq!(line.field("fleet_id"), Some(stage.fleet.as_str()));
    assert_eq!(line.field("agentsfleet_turn_id"), Some(turn.as_str()));
    stage.fixtures.cleanup().await;
}

/// Proactive Slack messages on runs without a reply thread succeed when Slack
/// is connected in the workspace and refuse with `UZ-AGT-023` when absent.
#[tokio::test]
async fn test_proactive_slack_message_requires_connected_workspace_grant() {
    let silent = held().await;
    let plane = silent.fixtures.plane();
    let target = ChannelTarget::parse("#ops").expect("valid target");
    let request = MessageRequest {
        fencing_token: silent.fence.as_u64(),
        item_id: Cow::Borrowed("0199a0b0-0000-7000-8000-0000000000bb"),
        call_number: 1,
        text: Cow::Borrowed("proactive update"),
        channel: Some(Cow::Borrowed("#ops")),
    };
    let run_id = silent.issued.run_id.clone();
    let ws = plane
        .standing(&silent.runner, run_id.clone(), silent.fence.as_u64())
        .await
        .expect("live standing")
        .workspace_id;
    let disconnected = plane
        .message(&silent.runner, run_id.clone(), &request, Some(&target))
        .await
        .err()
        .map(|error| error.code());
    assert_eq!(
        disconnected,
        Some(af_core::error_code::FLEET_PROVIDER_NOT_CONNECTED)
    );

    seed_slack_connection(&plane, &ws, silent.now).await;

    let prepared = plane
        .message(&silent.runner, run_id, &request, Some(&target))
        .await
        .expect("connected Slack prepares proactive interim");
    assert_eq!(
        (prepared.provider, prepared.destination.as_str()),
        (Provider::Slack, "ops")
    );
    assert_eq!(prepared.text, "proactive update");
    silent.fixtures.cleanup().await;
}

async fn seed_slack_connection(
    plane: &afd_fleet::run::RunService,
    ws: &af_core::id::Uuid7,
    now: jiff::Timestamp,
) {
    let raw = serde_json::value::RawValue::from_string(r#"{"bot_token":"xoxb-test"}"#.to_owned())
        .expect("json object");
    plane
        .vault
        .create(
            ws,
            &SecretName::parse(Provider::Slack.grant_key()).expect("slack grant key"),
            &SecretBody::parse(&raw, Kind::Connection).expect("connection secret body"),
            now,
        )
        .await
        .expect("slack connection seals");
}
