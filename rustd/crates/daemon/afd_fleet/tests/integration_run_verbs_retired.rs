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
use afd_vault::{Kind, SecretBody};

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

    seed_slack_connection(&silent.fixtures, &ws, silent.now).await;

    let prepared = plane
        .message(&silent.runner, run_id, &request, Some(&target))
        .await
        .expect("connected Slack prepares proactive interim");
    assert_eq!(
        (prepared.provider, prepared.destination.as_str()),
        (Provider::Slack, "ops")
    );
    assert_eq!(prepared.text, "proactive update");

    // Restricting Slack on the fleet refuses proactive delivery immediately.
    let fleet = plane
        .standing(
            &silent.runner,
            silent.issued.run_id.clone(),
            silent.fence.as_u64(),
        )
        .await
        .expect("standing")
        .fleet_id;
    silent
        .fixtures
        .restrict_vault(&fleet, Provider::Slack.grant_key())
        .await;
    let blocked = plane
        .message(
            &silent.runner,
            silent.issued.run_id.clone(),
            &request,
            Some(&target),
        )
        .await
        .err()
        .map(|error| error.code());
    assert_eq!(blocked, Some(af_core::error_code::ACCESS_RESTRICTED));
    silent.fixtures.cleanup().await;
}

/// A fleet restricted from Slack cannot reply back onto its Slack thread either.
#[tokio::test]
async fn test_restricted_slack_refuses_reply_message() {
    let stage = stage().await;
    let reply = Reply::To {
        connector: Provider::Slack.id(),
        address: THREAD,
    };
    let _turn = stage.admit(Producer::Webhook, "restricted", reply).await;
    let (run_id, run) = stage.assign_next(stage.fixtures.enrolled_at()).await;
    stage
        .fixtures
        .restrict_vault(&stage.fleet, Provider::Slack.grant_key())
        .await;
    let refused = stage
        .fixtures
        .plane()
        .message(
            &stage.runner,
            run_id,
            &MessageRequest {
                fencing_token: run.fence.as_u64(),
                item_id: Cow::Borrowed("0199a0b0-0000-7000-8000-0000000000cc"),
                call_number: 1,
                text: Cow::Borrowed("blocked reply"),
                channel: None,
            },
            None,
        )
        .await
        .err()
        .map(|error| error.code());
    assert_eq!(refused, Some(af_core::error_code::ACCESS_RESTRICTED));
    stage.fixtures.cleanup().await;
}

/// `replayed_effect` replays both same-run calls and `OncePerTurn` calls
/// recorded by an earlier run of the same turn without claiming fresh work.
#[tokio::test]
async fn test_replayed_effect_replays_same_run_and_prior_turn_run() {
    use afd_fleet::run::effect::{Claim, Effect, Landing};

    let stage = held().await;
    let plane = stage.fixtures.plane();
    let standing = plane
        .standing(
            &stage.runner,
            stage.issued.run_id.clone(),
            stage.fence.as_u64(),
        )
        .await
        .expect("live standing");
    let item_id = afd_db::test_util::mint_id();
    let effect = Effect {
        item_id: &item_id,
        call_number: 1,
        fencing_token: stage.fence.as_u64(),
        tool: "message",
        call: "call-key",
        landing: Landing::OncePerTurn,
    };
    assert_eq!(
        plane
            .replayed_effect(&standing, effect)
            .await
            .expect("empty"),
        None
    );

    let claimed = match plane.claim_effect(&standing, effect).await.expect("claim") {
        Claim::Fresh(claimed) => claimed,
        Claim::Done(stored) => {
            assert_eq!(stored, "", "first claim must be fresh");
            stage.fixtures.cleanup().await;
            return;
        }
    };
    claimed
        .record(&serde_json::json!({"text": "hi"}), r#"{"delivered":true}"#)
        .await
        .expect("record landed");
    assert_eq!(
        plane
            .replayed_effect(&standing, effect)
            .await
            .expect("same")
            .as_deref(),
        Some(r#"{"delivered":true}"#)
    );

    let next_fence = stage.fence.as_u64() + 1;
    let next_standing = seed_second_run(&stage.fixtures.database, &standing, next_fence).await;
    let next_item_id = afd_db::test_util::mint_id();
    let handed_over = Effect {
        item_id: &next_item_id,
        call_number: 1,
        fencing_token: next_fence,
        tool: "message",
        call: "call-key",
        landing: Landing::OncePerTurn,
    };
    assert_eq!(
        plane
            .replayed_effect(&next_standing, handed_over)
            .await
            .expect("cross-run replay")
            .as_deref(),
        Some(r#"{"delivered":true}"#)
    );
    stage.fixtures.cleanup().await;
}

async fn seed_second_run(
    database: &afd_db::Db,
    standing: &afd_fleet::run::Standing,
    next_fence: u64,
) -> afd_fleet::run::Standing {
    let mut next_standing = standing.clone();
    next_standing.run_id = afd_db::test_util::mint_id();
    let mut conn = database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO loops.runs \
           (id, thread_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
            runner_id, fencing_token, status, posture, provider, model, last_metered_at, \
            run_expires_at, created_at, updated_at) \
         SELECT $1, thread_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
                runner_id, $2, status, posture, provider, model, last_metered_at, \
                run_expires_at, created_at, updated_at \
           FROM loops.runs WHERE id = $3",
    )
    .bind(&next_standing.run_id)
    .bind(i64::try_from(next_fence).expect("fence fits i64"))
    .bind(&standing.run_id)
    .execute(&mut *conn)
    .await
    .expect("seed second run of same turn");
    next_standing
}

async fn seed_slack_connection(
    fixtures: &crate::support::Fixtures,
    ws: &af_core::id::Uuid7,
    now: jiff::Timestamp,
) {
    let tenant = fixtures.tenant_of(ws).await;
    let raw = serde_json::value::RawValue::from_string(r#"{"bot_token":"xoxb-test"}"#.to_owned())
        .expect("json object");
    fixtures
        .plane()
        .vault
        .tenant_upsert(
            &tenant,
            Provider::Slack.grant_key(),
            &SecretBody::parse(&raw, Kind::Connection).expect("connection secret body"),
            now,
        )
        .await
        .expect("slack connection seals");
}
