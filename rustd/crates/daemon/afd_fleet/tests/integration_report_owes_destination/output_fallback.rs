//! Live Postgres proofs for fleet proactive output destinations (`M268_003` §3):
//! cron fallback delivery, `quiet_ok` suppression, and `durable_task_report` delivery.

use afd_connector::Provider;
use afd_turns::{Producer, Reply};

use super::THREAD;
use super::stage::{Delivery, deliveries, owed_by, stage};
use crate::report_commit::RESPONSE_ACCEPTED;

async fn configure_output(stage: &super::stage::Stage, mode: &str) {
    sqlx::query(
        "UPDATE fleet.fleets \
         SET output_provider = 'slack', output_address = $2, output_mode = $3 \
         WHERE id = $1",
    )
    .bind(&stage.fleet)
    .bind(THREAD)
    .bind(mode)
    .execute(
        &mut *stage
            .fixtures
            .database
            .acquire()
            .await
            .expect("pooled connection"),
    )
    .await
    .expect("set fleet output destination");
}

/// A scheduled cron turn with `reply_provider = NULL` delivers to the fleet's
/// configured Slack output destination, while interactive web chat (`Steer`) does not.
#[tokio::test(flavor = "multi_thread")]
async fn integration_cron_turn_delivers_to_fleet_output_destination() {
    let stage = stage().await;
    configure_output(&stage, "always").await;

    stage
        .admit(Producer::Steer, "interactive", Reply::None)
        .await;
    let cron_turn = stage
        .admit(Producer::ScheduleFire, "nightly-check", Reply::None)
        .await;

    assert_eq!(
        owed_by(stage.run_next(0).await),
        None,
        "interactive steer stays in chat"
    );
    owed_by(stage.run_next(1).await).expect("cron turn delivers to fleet output destination");
    assert_eq!(
        deliveries(&stage.fixtures, &stage.fleet).await,
        vec![Delivery {
            provider: Provider::Slack.id().to_owned(),
            destination: Some(THREAD.to_owned()),
            turn_id: cron_turn,
            answer: RESPONSE_ACCEPTED.to_owned(),
        }],
    );

    stage.fixtures.cleanup().await;
}

/// `quiet_ok` suppresses outbound delivery when a proactive run emits `NO_ACTION`,
/// while still delivering substantive findings.
#[tokio::test(flavor = "multi_thread")]
async fn should_suppress_quiet_ok_outbound_delivery() {
    let stage = stage().await;
    configure_output(&stage, "quiet_ok").await;

    stage
        .admit(Producer::ScheduleFire, "quiet-tick", Reply::None)
        .await;
    let alert_turn = stage
        .admit(Producer::ScheduleFire, "alert-tick", Reply::None)
        .await;

    let now0 = stage.fixtures.enrolled_at();
    let (run0, held0) = stage.assign_next(now0).await;
    let settled0 = stage
        .report(&run0, &held0, "NO_ACTION\nAll checks green.", now0)
        .await
        .expect("quiet report settles");
    assert_eq!(owed_by(settled0), None, "NO_ACTION suppresses delivery");

    let now1 = af_core::clock::after(now0, std::time::Duration::from_secs(60));
    let (run1, held1) = stage.assign_next(now1).await;
    let settled1 = stage
        .report(&run1, &held1, RESPONSE_ACCEPTED, now1)
        .await
        .expect("alert report settles");
    owed_by(settled1).expect("substantive report delivers");

    assert_eq!(
        deliveries(&stage.fixtures, &stage.fleet).await,
        vec![Delivery {
            provider: Provider::Slack.id().to_owned(),
            destination: Some(THREAD.to_owned()),
            turn_id: alert_turn,
            answer: RESPONSE_ACCEPTED.to_owned(),
        }],
    );

    stage.fixtures.cleanup().await;
}

/// A durable task stop report (`DurableTaskReport`) originating from a cron or webhook
/// delivers its final summary to the fleet's configured Slack output destination.
#[tokio::test(flavor = "multi_thread")]
async fn integration_connected_fleet_wakes_on_event_runs_durable_task_and_delivers_output() {
    let stage = stage().await;
    configure_output(&stage, "always").await;

    let report_turn = stage
        .admit(Producer::DurableTaskReport, "task-stop-report", Reply::None)
        .await;
    owed_by(stage.run_next(0).await).expect("durable task report delivers to fleet output");
    assert_eq!(
        deliveries(&stage.fixtures, &stage.fleet).await,
        vec![Delivery {
            provider: Provider::Slack.id().to_owned(),
            destination: Some(THREAD.to_owned()),
            turn_id: report_turn,
            answer: RESPONSE_ACCEPTED.to_owned(),
        }],
    );

    stage.fixtures.cleanup().await;
}
