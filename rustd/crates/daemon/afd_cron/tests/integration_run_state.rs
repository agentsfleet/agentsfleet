//! Native schedules are armed immediately on create and reflect their active
//! `thread.timers.fire_at` in `Schedule::view`.
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

#[path = "support/cron_lane.rs"]
mod support;

use afd_api_wire::schedule::RunState;
use afd_cron::{Change, DesiredStatus, NewSchedule, Source};
use jiff::Timestamp;

use self::support::{CronLane, SEED_AT};

const NIGHTLY: &str = "0 3 * * *";
/// 2025-10-10T03:00:00Z: the first 03:00 after `SEED_AT` (2025-10-09T08:53:20Z).
const NEXT_NIGHT: Timestamp = Timestamp::constant(1_760_065_200, 0);

#[tokio::test]
async fn a_native_schedule_is_immediately_scheduled_and_clears_when_paused() {
    let lane = CronLane::open().await;
    let fleet = lane.fleet_id();
    let created = lane
        .store
        .create(
            &lane.workspace_id(),
            NewSchedule {
                fleet: &fleet,
                source: Source::Api,
                cron: NIGHTLY,
                timezone: "UTC",
                message: "exact nightly",
                once: false,
                exact_timing: true,
                max_iterations: None,
                daemon: true,
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect("admitted");

    let view = created.view(SEED_AT);
    assert_eq!(view.run_state, RunState::Scheduled);
    assert_eq!(view.next_run_at, Some(NEXT_NIGHT));
    assert!(view.description.ends_with(" (UTC)"));

    let paused = lane
        .store
        .change_in_workspace(
            &lane.workspace_id(),
            &fleet,
            &created.schedule_id,
            Change {
                desired_status: Some(DesiredStatus::Paused),
                ..Change::default()
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect("exists");
    let paused_view = paused.view(SEED_AT);
    assert_eq!(paused_view.run_state, RunState::Paused);
    assert_eq!(paused_view.next_run_at, None);
}
