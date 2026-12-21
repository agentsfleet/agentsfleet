//! Retired-connector refusal proof for `RunService::message`.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;

use af_wire::message_verb::MessageRequest;
use afd_connector::Provider;
use afd_turns::{Producer, Reply};

use crate::integration_report_owes_destination::stage::stage;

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
