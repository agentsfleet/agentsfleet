//! Native schedule create, pause, resume, and delete record atomic activity receipts.

use afd_cron::{Change, DesiredStatus};

use super::fixture::*;
use crate::support::CronLane;

#[tokio::test]
async fn schedule_create_pause_resume_and_delete_record_receipts_and_sync_timers() {
    let lane = CronLane::open().await;
    let created = registered(&lane).await;
    let id = &created.schedule_id;
    assert!(created.next_fire_at.is_some());

    let paused = change(
        &lane,
        &created,
        Change {
            desired_status: Some(DesiredStatus::Paused),
            ..Change::default()
        },
    )
    .await;
    assert_eq!(paused.desired_status, DesiredStatus::Paused);
    assert_eq!(paused.next_fire_at, None);

    let resumed = change(
        &lane,
        &paused,
        Change {
            desired_status: Some(DesiredStatus::Active),
            ..Change::default()
        },
    )
    .await;
    assert_eq!(resumed.desired_status, DesiredStatus::Active);
    assert!(resumed.next_fire_at.is_some());

    let deleted = lane
        .store
        .delete_in_workspace(&lane.workspace_id(), &lane.fleet_id(), id)
        .await
        .expect("delete succeeds");
    assert!(deleted);

    let expected = vec![
        changed(id, "created", "active", MESSAGE),
        changed(id, "paused", "paused", MESSAGE),
        changed(id, "changed", "active", MESSAGE),
        fact(id, "schedule_removed", "removed", MESSAGE),
    ];
    same_facts(receipts(&lane).await, expected);
    no_work(&lane).await;
}
