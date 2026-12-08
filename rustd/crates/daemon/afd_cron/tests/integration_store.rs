//! Native schedule creation, workspace isolation, caps, and cascade delete.
#![expect(
    clippy::expect_used,
    reason = "test target: unmet preconditions fail loudly"
)]

#[path = "support/cron_lane.rs"]
mod support;

use afd_cron::{DesiredStatus, NewSchedule, Refused, ScheduleCaps, Source};
use afd_db::test_util::mint_id;

use self::support::{CronLane, SEED_AT};

#[tokio::test]
async fn create_persists_schedule_and_active_timer_atomically() {
    let lane = CronLane::open().await;
    let created = lane.create("0 3 * * *").await;

    assert_eq!(created.fleet_id, lane.fleet_id());
    assert_eq!(created.source, Source::Api);
    assert_eq!(created.desired_status, DesiredStatus::Active);
    assert_eq!(created.resource_version, 1);
    assert!(created.next_fire_at.is_some());
    assert_eq!(lane.count().await, 1);

    let mut conn = lane.connection().await;
    let timer_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM thread.timers \
         WHERE schedule_id = $1 AND timer_type = 'cron' \
           AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .bind(&created.schedule_id)
    .fetch_one(&mut *conn)
    .await
    .expect("count timers");
    assert_eq!(timer_count, 1);
}

#[tokio::test]
async fn create_under_foreign_workspace_refuses_no_such_fleet() {
    let lane = CronLane::open().await;
    let foreign_workspace = mint_id();
    let fleet = lane.fleet_id();
    let refused = lane
        .store
        .create(
            &foreign_workspace,
            NewSchedule {
                fleet: &fleet,
                source: Source::Api,
                cron: "0 3 * * *",
                timezone: "UTC",
                message: "nope",
                once: false,
                exact_timing: false,
                max_iterations: None,
                daemon: true,
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect_err("foreign workspace refused");
    assert_eq!(refused, Refused::NoSuchFleet);
    assert_eq!(lane.count().await, 0);
}

#[tokio::test]
async fn schedule_caps_enforce_fleet_authored_and_total_limits() {
    let lane = CronLane::open().await;
    let capped = lane
        .store
        .clone()
        .with_caps(ScheduleCaps::new(2, 3).expect("valid tight test caps"));
    let fleet = lane.fleet_id();

    for i in 0..2 {
        capped
            .create(
                &lane.workspace_id(),
                NewSchedule {
                    fleet: &fleet,
                    source: Source::Fleet,
                    cron: "0 3 * * *",
                    timezone: "UTC",
                    message: &format!("fleet-{i}"),
                    once: false,
                    exact_timing: false,
                    max_iterations: None,
                    daemon: true,
                },
                SEED_AT,
            )
            .await
            .expect("db")
            .expect("within fleet cap");
    }

    let fleet_refused = capped
        .create(
            &lane.workspace_id(),
            NewSchedule {
                fleet: &fleet,
                source: Source::Fleet,
                cron: "0 4 * * *",
                timezone: "UTC",
                message: "fleet-over",
                once: false,
                exact_timing: false,
                max_iterations: None,
                daemon: true,
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect_err("fleet cap reached");
    assert_eq!(fleet_refused, Refused::FleetCapReached);

    // Operator API schedule still fits under total cap (3).
    capped
        .create(
            &lane.workspace_id(),
            NewSchedule {
                fleet: &fleet,
                source: Source::Api,
                cron: "0 5 * * *",
                timezone: "UTC",
                message: "api-3rd",
                once: false,
                exact_timing: false,
                max_iterations: None,
                daemon: true,
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect("within total cap");

    let total_refused = capped
        .create(
            &lane.workspace_id(),
            NewSchedule {
                fleet: &fleet,
                source: Source::Api,
                cron: "0 6 * * *",
                timezone: "UTC",
                message: "api-over",
                once: false,
                exact_timing: false,
                max_iterations: None,
                daemon: true,
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect_err("total cap reached");
    assert_eq!(total_refused, Refused::TooMany);
}
