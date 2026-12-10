//! Guarded runner schedule writes respect `Precondition` and idempotent item keys.
#![expect(
    clippy::expect_used,
    reason = "test target: unmet preconditions fail loudly"
)]

#[path = "support/cron_lane.rs"]
mod support;

use std::pin::Pin;

use afd_cron::{Change, DesiredStatus, NewSchedule, Refused, Source};
use afd_db::Precondition;
use afd_db::test_util::mint_id;
use sqlx::PgConnection;

use self::support::{CronLane, SEED_AT};

#[derive(Debug)]
struct StaticGuard(bool);

impl Precondition for StaticGuard {
    fn holds<'c>(
        &'c self,
        _connection: &'c mut PgConnection,
    ) -> Pin<Box<dyn Future<Output = sqlx::Result<bool>> + Send + 'c>> {
        let ok = self.0;
        Box::pin(async move { Ok(ok) })
    }
}

#[tokio::test]
async fn create_guarded_is_idempotent_by_item_id_and_respects_guard() {
    let lane = CronLane::open().await;
    let fleet = lane.fleet_id();
    let item = mint_id();
    let new = NewSchedule {
        fleet: &fleet,
        source: Source::Fleet,
        cron: "0 9 * * 1",
        timezone: "UTC",
        message: "weekly check",
        once: false,
        exact_timing: false,
        max_iterations: None,
        daemon: true,
    };

    let refused = lane
        .store
        .create_guarded(
            &lane.workspace_id(),
            &item,
            new,
            SEED_AT,
            &StaticGuard(false),
        )
        .await
        .expect("db")
        .expect_err("unheld guard refuses");
    assert_eq!(refused, Refused::Unheld);
    assert_eq!(lane.count().await, 0);

    let first = lane
        .store
        .create_guarded(
            &lane.workspace_id(),
            &item,
            new,
            SEED_AT,
            &StaticGuard(true),
        )
        .await
        .expect("db")
        .expect("held guard admits");
    let retried = lane
        .store
        .create_guarded(
            &lane.workspace_id(),
            &item,
            new,
            SEED_AT,
            &StaticGuard(true),
        )
        .await
        .expect("db")
        .expect("retry replays same row");
    assert_eq!(retried.schedule_id, first.schedule_id);
    assert_eq!(lane.count().await, 1);
}

#[tokio::test]
async fn change_and_delete_guarded_refuse_when_unheld_and_apply_when_held() {
    let lane = CronLane::open().await;
    let created = lane.create("0 9 * * 1").await;

    let refused = lane
        .store
        .change_guarded(
            &lane.fleet_id(),
            &created.schedule_id,
            Change {
                desired_status: Some(DesiredStatus::Paused),
                ..Change::default()
            },
            SEED_AT,
            &StaticGuard(false),
        )
        .await
        .expect("db")
        .expect_err("unheld refuses");
    assert_eq!(refused, Refused::Unheld);

    let paused = lane
        .store
        .change_guarded(
            &lane.fleet_id(),
            &created.schedule_id,
            Change {
                desired_status: Some(DesiredStatus::Paused),
                ..Change::default()
            },
            SEED_AT,
            &StaticGuard(true),
        )
        .await
        .expect("db")
        .expect("held")
        .expect("exists");
    assert_eq!(paused.desired_status, DesiredStatus::Paused);

    let del_refused = lane
        .store
        .delete_guarded(&lane.fleet_id(), &created.schedule_id, &StaticGuard(false))
        .await
        .expect("db")
        .expect_err("unheld delete refuses");
    assert_eq!(del_refused, Refused::Unheld);

    let deleted = lane
        .store
        .delete_guarded(&lane.fleet_id(), &created.schedule_id, &StaticGuard(true))
        .await
        .expect("db")
        .expect("held");
    assert!(deleted);
    assert_eq!(lane.count().await, 0);
}
