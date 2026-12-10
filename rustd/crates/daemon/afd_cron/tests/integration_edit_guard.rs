//! Conditional (`If-Match`) schedule edits guard against stale/missing tags,
//! empty patches, and foreign workspaces while resyncing `thread.timers`.
#![expect(
    clippy::expect_used,
    reason = "test target: unmet preconditions fail loudly"
)]

#[path = "support/cron_lane.rs"]
mod support;

use af_core::error_code;
use afd_api_wire::schedule::Patch;
use afd_cron::{EditRequest, NewSchedule, Schedule, Source};
use serde_json::json;

use self::support::{CronLane, SEED_AT};

async fn edit_body(
    lane: &CronLane,
    schedule: &Schedule,
    body: serde_json::Value,
    expected: Option<&str>,
) -> afd_cron::Result<Schedule> {
    let patch: Patch = serde_json::from_value(body).expect("patch decodes");
    lane.store
        .edit(
            EditRequest {
                workspace: &lane.workspace_id(),
                fleet: &lane.fleet_id(),
                schedule: &schedule.schedule_id,
                expected,
                patch: &patch,
            },
            SEED_AT,
        )
        .await
}

#[tokio::test]
async fn conditional_edit_rejects_missing_or_stale_tag_and_empty_patch() {
    let lane = CronLane::open().await;
    let created = lane.create("0 3 * * *").await;

    let missing_tag = edit_body(&lane, &created, json!({"cron": "0 4 * * *"}), None)
        .await
        .expect_err("missing tag refused");
    assert_eq!(missing_tag.code(), error_code::FLEET_PRECONDITION);

    let stale_tag = edit_body(
        &lane,
        &created,
        json!({"cron": "0 4 * * *"}),
        Some("\"wrong-etag\""),
    )
    .await
    .expect_err("stale tag refused");
    assert_eq!(stale_tag.code(), error_code::FLEET_STALE);
    assert_eq!(stale_tag.etag(), Some(created.etag().as_str()));

    let empty_patch = edit_body(&lane, &created, json!({}), Some(&created.etag()))
        .await
        .expect_err("empty patch refused");
    assert_eq!(empty_patch.code(), error_code::INVALID_REQUEST);

    let edited = edit_body(
        &lane,
        &created,
        json!({"cron": "0 5 * * *", "exact_timing": true}),
        Some(&created.etag()),
    )
    .await
    .expect("valid conditional edit lands");
    assert_eq!(edited.cron, "0 5 * * *");
    assert!(edited.exact_timing);
    assert_eq!(edited.resource_version, created.resource_version + 1);
    assert!(edited.next_fire_at.is_some());
}

#[tokio::test]
async fn conditional_edit_rearms_one_off_timer_in_thread_timers() {
    let lane = CronLane::open().await;
    let fleet = lane.fleet_id();
    let created = lane
        .store
        .create(
            &lane.workspace_id(),
            NewSchedule {
                fleet: &fleet,
                source: Source::Fleet,
                cron: "0 3 * * *",
                timezone: "UTC",
                message: "one-off",
                once: true,
                exact_timing: true,
                max_iterations: None,
                daemon: false,
            },
            SEED_AT,
        )
        .await
        .expect("db")
        .expect("admitted");

    let edited = edit_body(
        &lane,
        &created,
        json!({"cron": "30 6 * * *"}),
        Some(&created.etag()),
    )
    .await
    .expect("edit one-off succeeds");
    assert!(edited.next_fire_at.is_some());
    assert_ne!(edited.next_fire_at, created.next_fire_at);

    let mut conn = lane.connection().await;
    let active_timers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM thread.timers \
         WHERE schedule_id = $1 AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .bind(&edited.schedule_id)
    .fetch_one(&mut *conn)
    .await
    .expect("count active timers");
    assert_eq!(active_timers, 1, "old timer cancelled and new timer armed");
}
