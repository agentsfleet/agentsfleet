//! Scoped reads, cross-fleet hiding, and unreadable enum row refusal.
#![expect(
    clippy::expect_used,
    reason = "test target: unmet preconditions fail loudly"
)]

#[path = "support/cron_lane.rs"]
mod support;

use af_core::error_code;
use afd_db::test_util::mint_id;

use self::support::CronLane;

const NIGHTLY: &str = "0 3 * * *";

#[tokio::test]
async fn reads_are_scoped_by_workspace_and_fleet() {
    let lane = CronLane::open().await;
    let created = lane.create(NIGHTLY).await;

    let listed = lane
        .store
        .list_in_workspace(&lane.workspace_id(), &lane.fleet_id())
        .await
        .expect("list");
    assert_eq!(listed.len(), 1);
    let unscoped = lane
        .store
        .list(&lane.fleet_id())
        .await
        .expect("unscoped list");
    assert_eq!(unscoped.len(), 1);
    assert_eq!(
        listed.first().map(|s| &s.schedule_id),
        Some(&created.schedule_id)
    );

    let one = lane
        .store
        .one_in_workspace(&lane.workspace_id(), &lane.fleet_id(), &created.schedule_id)
        .await
        .expect("one");
    assert_eq!(
        one.map(|s| s.schedule_id),
        Some(created.schedule_id.clone())
    );

    let foreign_workspace = mint_id();
    assert_eq!(
        lane.store
            .list_in_workspace(&foreign_workspace, &lane.fleet_id())
            .await
            .expect("foreign list")
            .len(),
        0
    );
    assert_eq!(
        lane.store
            .one_in_workspace(&foreign_workspace, &lane.fleet_id(), &created.schedule_id)
            .await
            .expect("foreign one"),
        None
    );
}

#[tokio::test]
async fn an_unreadable_enum_column_fails_loudly() {
    let lane = CronLane::open().await;
    let created = lane.create(NIGHTLY).await;

    let mut conn = lane.connection().await;
    for (column, statement) in [
        (
            "source",
            "UPDATE fleet.schedules SET source = $2 WHERE id = $1",
        ),
        (
            "desired_status",
            "UPDATE fleet.schedules SET desired_status = $2 WHERE id = $1",
        ),
    ] {
        sqlx::query(statement)
            .bind(&created.schedule_id)
            .bind("from-a-newer-build")
            .execute(&mut *conn)
            .await
            .expect("corrupt column");
        let err = lane
            .store
            .one(&lane.fleet_id(), &created.schedule_id)
            .await
            .expect_err("unreadable column refused");
        assert_eq!(err.code(), error_code::INTERNAL_DB_QUERY, "{column}");

        sqlx::query(
            "UPDATE fleet.schedules SET source = 'api', desired_status = 'active' WHERE id = $1",
        )
        .bind(&created.schedule_id)
        .execute(&mut *conn)
        .await
        .expect("restore row");
    }
}
