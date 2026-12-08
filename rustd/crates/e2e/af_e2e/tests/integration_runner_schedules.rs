//! A running fleet keeps its own schedules on the daemon's plane:
//! creating, listing, the fence, and the fleet's own schedule cap.
//!
//! Each case boots the daemon against the lane's Postgres and NATS, verifying
//! both `fleet.schedules` and the transactional `thread.timers` row created in
//! the same transaction. The fleet is always the run's: no body here names one.
//! The edits are in `integration_runner_schedules_edit`, the runs in
//! `integration_runner_schedules_runs`.
//!
//! Named `integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it just built"
)]

use af_core::id::Uuid7;
use afd_cron::Source;
use agentsfleetd::supervisor::Supervisor;
use reqwest::Method;
use serde_json::json;

use crate::schedules::{Assigned, KOLKATA, WEEKLY, itemized};

/// A valid create stores a `fleet`-sourced row and its native `thread.timers`
/// row transactionally, and the fleet's own list returns it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_fleet_creates_its_own_schedule() {
    let mut supervisor = Supervisor::new();
    let assigned = Box::pin(Assigned::boot(&mut supervisor)).await;

    let (status, created) = assigned.create(false).await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["source"], "fleet");
    assert_eq!(created["once"], false);
    assert_eq!(created["timezone"], KOLKATA);
    assert_eq!(created["run_state"], "scheduled");
    let schedule_id = created["schedule_id"].as_str().expect("an id");
    assert_eq!(assigned.held(Some(Source::Fleet)).await, 1);
    assert_eq!(assigned.timers(schedule_id).await, 1);

    let (status, listed) = assigned.call(Method::GET, &assigned.fenced(""), None).await;
    assert_eq!(status, 200, "{listed}");
    let schedules = listed["schedules"].as_array().expect("a list");
    assert_eq!(schedules.len(), 1);
    assert_eq!(schedules[0]["schedule_id"], created["schedule_id"]);
    assert_eq!(schedules[0]["source"], "fleet");
    assigned.finish(supervisor).await;
}

/// A create whose schedule committed but whose answer never reached its item
/// is retried with the same item: the retry answers the same schedule,
/// and the fleet holds one schedule and one active timer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retried_create_whose_answer_was_lost_creates_one_schedule() {
    let mut supervisor = Supervisor::new();
    let assigned = Box::pin(Assigned::boot(&mut supervisor)).await;
    let body = itemized(json!({"fencing_token": assigned.fence, "cron": WEEKLY,
                               "timezone": KOLKATA, "message": "weekly check", "once": false}));
    let (status, first) = assigned
        .call(Method::POST, &assigned.path(""), Some(&body))
        .await;
    assert_eq!(status, 201, "{first}");
    let item = Uuid7::parse(body["item_id"].as_str().expect("the item id"))
        .expect("the suite mints canonical ids");
    // What a record that failed after the create committed leaves behind.
    let dropped = sqlx::query("DELETE FROM thread.items WHERE id = $1")
        .bind(&item)
        .execute(&mut *assigned.connection().await)
        .await
        .expect("the stored answer is dropped");
    assert_eq!(dropped.rows_affected(), 1, "the first answer was stored");

    let (status, retried) = assigned
        .call(Method::POST, &assigned.path(""), Some(&body))
        .await;

    assert_eq!(status, 201, "{retried}");
    assert_eq!(first["schedule_id"], body["item_id"], "keyed by its call");
    assert_eq!(retried["schedule_id"], first["schedule_id"]);
    assert_eq!(assigned.held(Some(Source::Fleet)).await, 1);
    let schedule_id = retried["schedule_id"].as_str().expect("an id");
    assert_eq!(assigned.timers(schedule_id).await, 1);
    assigned.finish(supervisor).await;
}

/// One run may create two schedules at once: each is keyed by its own id, so
/// neither is refused as the other's duplicate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_one_run_creates_two_schedules_at_once() {
    let mut supervisor = Supervisor::new();
    let assigned = Box::pin(Assigned::boot(&mut supervisor)).await;

    let ((first_status, first), (second_status, second)) =
        tokio::join!(assigned.create(false), assigned.create(true));
    assert_eq!(
        (first_status, second_status),
        (201, 201),
        "{first} {second}"
    );
    assert_ne!(first["schedule_id"], second["schedule_id"]);
    assert_eq!(assigned.held(Some(Source::Fleet)).await, 2);
    assigned.finish(supervisor).await;
}

/// A holder the fleet has moved past stores nothing and reads nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_stale_fence_schedule_refused() {
    let mut supervisor = Supervisor::new();
    let assigned = Box::pin(Assigned::boot(&mut supervisor)).await;
    assigned.supersede().await;

    let (status, refused) = assigned.create(false).await;
    assert_eq!(status, 409, "{refused}");
    assert_eq!(refused["error_code"], "UZ-RUN-005");
    assert_eq!(assigned.held(None).await, 0);
    let (status, _) = assigned.call(Method::GET, &assigned.fenced(""), None).await;
    assert_eq!(status, 409, "a superseded holder reads nothing either");
    assigned.finish(supervisor).await;
}

/// A fleet holding the default fleet-authored cap (16) refuses the seventeenth
/// fleet-authored schedule with `409` (`UZ-SCHED-009`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_fleet_schedule_cap_refuses_seventeenth_schedule() {
    let mut supervisor = Supervisor::new();
    let assigned = Box::pin(Assigned::boot(&mut supervisor)).await;
    for _ in 0..16 {
        assigned.seed(Source::Fleet).await;
    }

    let (status, refused) = assigned.create(false).await;
    assert_eq!(status, 409, "{refused}");
    assert_eq!(refused["error_code"], "UZ-SCHED-009");
    assert_eq!(assigned.held(Some(Source::Fleet)).await, 16);
    assigned.finish(supervisor).await;
}
