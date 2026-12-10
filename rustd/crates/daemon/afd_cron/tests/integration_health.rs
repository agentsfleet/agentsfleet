//! Health snapshot tracks active, paused, and overdue one-shot timer counts.
#![cfg(feature = "test-util")]
#![expect(clippy::expect_used, reason = "live store fixtures fail loudly")]
#[path = "support/cron_lane.rs"]
mod support;

use afd_cron::{Change, DesiredStatus};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use support::{CronLane, SEED_AT};

fn change(after: [u64; 7], before: [u64; 7]) -> Vec<i128> {
    after
        .into_iter()
        .zip(before)
        .map(|(a, b)| i128::from(a) - i128::from(b))
        .collect()
}

#[tokio::test]
async fn health_tracks_real_states_and_refuses_a_closed_database() {
    let lane = CronLane::open().await;
    let now = Timestamp::now();
    let before = lane.store.health(now).await.expect("initial real snapshot");
    let row = lane.create("0 3 * * *").await;
    let after = lane.store.health(now).await.expect("created snapshot");
    assert_eq!(change(after, before), [1, 0, 0, 1, 0, 0, 0]);

    lane.store
        .change_in_workspace(
            &lane.workspace_id(),
            &lane.fleet_id(),
            &row.schedule_id,
            Change {
                desired_status: Some(DesiredStatus::Paused),
                ..Change::default()
            },
            SEED_AT,
        )
        .await
        .expect("pause")
        .expect("schedule exists");
    let paused = lane.store.health(now).await.expect("paused snapshot");
    assert_eq!(change(paused, after), [-1, 1, 0, -1, 0, 0, 0]);

    let mut connection = lane.database.acquire().await.expect("fixture connection");
    sqlx::query(
        "INSERT INTO thread.timers \
         (id, workspace_id, fleet_id, thread_id, timer_type, prompt, fire_at, cancel_condition, \
          exact_timing, fired_count, daemon, created_at, updated_at) \
         VALUES ($1, $2, $3, $3, 'one_shot', 'overdue', $4::timestamptz - interval '1 second', \
                 'never', true, 0, false, now(), now())",
    )
    .bind(afd_db::test_util::mint_id())
    .bind(&lane.workspace)
    .bind(&lane.fleet)
    .bind(now.to_sqlx())
    .execute(&mut *connection)
    .await
    .expect("seed overdue one-shot timer");
    drop(connection);
    let overdue = lane.store.health(now).await.expect("overdue snapshot");
    assert_eq!(change(overdue, paused), [0, 0, 0, 0, 0, 0, 1]);

    lane.database.close().await;
    lane.store
        .health(now)
        .await
        .expect_err("a closed database cannot yield a snapshot");
}
