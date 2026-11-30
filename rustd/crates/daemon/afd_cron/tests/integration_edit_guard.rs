//! A person's schedule edit, against a row that is not free to take it, with a
//! body that is not the schedule's own fields, and against a one-off whose
//! instant the edit moves.
//!
//! The refusals are proved with the tag the caller would really hold, so a
//! pass means the row's state or the body refused the edit and not a stale
//! version.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

#[path = "support/cron_lane.rs"]
mod support;

use af_core::error_code::{FLEET_PRECONDITION, FLEET_STALE, INVALID_REQUEST};
use afd_api_wire::schedule::Patch;
use afd_cron::error::detail::{DELETING, INVALID_PATCH, SYNC_HELD, TAG_REQUIRED, TAG_STALE};
use afd_cron::{Change, DesiredStatus, EditRequest, NewSchedule, Schedule, Source};
use jiff::tz::TimeZone;

use self::support::{CronLane, SEED_AT};

/// 09:05 UTC on 15 March: the one-off's minute, whichever year is next.
const ONCE_CRON: &str = "5 9 15 3 *";

/// The same day at 09:10, where the edit moves it.
const MOVED_CRON: &str = "10 9 15 3 *";

/// Edits `schedule`'s expression to `cron`, with the tag it carries now.
async fn edit(lane: &CronLane, schedule: &Schedule, cron: &str) -> afd_cron::Result<Schedule> {
    edit_body(lane, schedule, serde_json::json!({ "cron": cron })).await
}

/// Edits `schedule` with the PATCH body `body`, with the tag it carries now.
async fn edit_body(
    lane: &CronLane,
    schedule: &Schedule,
    body: serde_json::Value,
) -> afd_cron::Result<Schedule> {
    let (workspace, fleet) = (lane.workspace_id(), lane.fleet_id());
    let etag = schedule.etag();
    let patch: Patch = serde_json::from_value(body).expect("a body the wire type decodes");
    lane.store
        .edit(
            EditRequest {
                workspace: &workspace,
                fleet: &fleet,
                schedule: &schedule.schedule_id,
                expected: Some(&etag),
                patch: &patch,
            },
            &CronLane::token(),
        )
        .await
}

/// `schedule` as the table holds it now.
async fn reread(lane: &CronLane, schedule: &Schedule) -> Schedule {
    lane.store
        .one(&lane.fleet_id(), &schedule.schedule_id)
        .await
        .expect("the lane's Postgres must answer")
        .expect("the schedule is still there")
}

#[tokio::test]
#[ignore = "needs the lane's Postgres and NATS"]
async fn an_edit_while_a_sync_holds_the_row_is_refused_and_writes_nothing() {
    let lane = CronLane::open().await;
    // Born held: the creating request keeps the fence until it has pushed.
    let held = lane.create("key-edit-held", "0 3 * * *").await;

    let refused = edit(&lane, &held, "0 4 * * *")
        .await
        .expect_err("a row a live syncer holds must not take an edit");

    assert_eq!(refused.detail(), SYNC_HELD);
    assert_eq!(reread(&lane, &held).await.cron, "0 3 * * *");
}

#[tokio::test]
#[ignore = "needs the lane's Postgres and NATS"]
async fn an_edit_to_a_schedule_being_removed_is_refused() {
    let lane = CronLane::open().await;
    let settled = lane.settled("key-edit-deleting", "0 3 * * *").await;
    let remover = CronLane::token();
    let deleting = lane
        .store
        .claim_change(
            &lane.fleet_id(),
            &settled.schedule_id,
            Change {
                desired_status: Some(DesiredStatus::Deleting),
                ..Change::default()
            },
            &remover,
        )
        .await
        .expect("the lane's Postgres must answer")
        .expect("the schedule is claimable for deletion");
    // The remover stalled: its run lapsed, so only the intent still says no.
    lane.expire_run(&deleting.schedule_id).await;
    let deleting = reread(&lane, &deleting).await;

    let refused = edit(&lane, &deleting, "0 4 * * *")
        .await
        .expect_err("a schedule on its way out must not be edited back to life");

    assert_eq!(refused.detail(), DELETING);
    assert_eq!(refused.current_state(), Some("deleting"));
    let stored = reread(&lane, &deleting).await;
    assert_eq!(stored.desired_status, DesiredStatus::Deleting);
    assert_eq!(stored.cron, "0 3 * * *");
}

/// Every schedule is an independent row with no recipe under it: an
/// `override` body is not an edit at all, whatever rides beside it, and a body
/// naming no field is refused as a malformed patch and writes nothing, while
/// the same change sent as the schedule's own field is taken.
#[tokio::test]
#[ignore = "needs the lane's Postgres and NATS"]
async fn an_edit_that_names_no_field_is_refused() {
    let lane = CronLane::open().await;
    let settled = lane.settled("key-edit-override", "0 3 * * *").await;

    for body in [
        serde_json::json!({ "override": { "cron": "0 4 * * *" } }),
        serde_json::json!({ "override": null }),
        serde_json::json!({ "override": { "message": "東京 🦉" }, "cron": "0 4 * * *" }),
    ] {
        let undecoded = serde_json::from_value::<Patch>(body.clone())
            .expect_err("an `override` body is not a schedule edit");
        assert!(
            undecoded
                .to_string()
                .starts_with("unknown field `override`"),
            "{body}: {undecoded}"
        );
    }
    let refused = edit_body(&lane, &settled, serde_json::json!({}))
        .await
        .expect_err("a body that names no field is refused");
    assert_eq!(
        (refused.code(), refused.detail()),
        (INVALID_REQUEST, INVALID_PATCH)
    );
    let stored = reread(&lane, &settled).await;
    assert_eq!(
        (stored.cron.as_str(), stored.resource_version),
        ("0 3 * * *", settled.resource_version),
        "a refused body changes nothing"
    );

    let edited = edit(&lane, &stored, "0 4 * * *")
        .await
        .expect("the schedule's own field is taken");
    assert_eq!(edited.cron, "0 4 * * *");
}

/// Edits `schedule` to `cron` as `expected` names its tag, which is none when `None`.
async fn edit_tagged(
    lane: &CronLane,
    schedule: &Schedule,
    expected: Option<&str>,
) -> afd_cron::Result<Schedule> {
    let (workspace, fleet) = (lane.workspace_id(), lane.fleet_id());
    let patch: Patch =
        serde_json::from_value(serde_json::json!({ "cron": "0 4 * * *" })).expect("a wire body");
    lane.store
        .edit(
            EditRequest {
                workspace: &workspace,
                fleet: &fleet,
                schedule: &schedule.schedule_id,
                expected,
                patch: &patch,
            },
            &CronLane::token(),
        )
        .await
}

#[tokio::test]
#[ignore = "needs the lane's Postgres and NATS"]
async fn an_edit_without_a_tag_is_refused_as_a_missing_precondition() {
    let lane = CronLane::open().await;
    let settled = lane.settled("key-edit-untagged", "0 3 * * *").await;

    let refused = edit_tagged(&lane, &settled, None)
        .await
        .expect_err("an edit that names no tag must not be taken");

    assert_eq!(
        (refused.code(), refused.detail()),
        (FLEET_PRECONDITION, TAG_REQUIRED)
    );
    assert_eq!(refused.etag(), None);
    assert_eq!(reread(&lane, &settled).await.cron, "0 3 * * *");
}

#[tokio::test]
#[ignore = "needs the lane's Postgres and NATS"]
async fn an_edit_with_a_stale_tag_is_refused_with_the_tag_the_row_holds_now() {
    let lane = CronLane::open().await;
    let settled = lane.settled("key-edit-stale", "0 3 * * *").await;

    let refused = edit_tagged(&lane, &settled, Some("\"not-the-schedules-tag\""))
        .await
        .expect_err("a tag the row does not hold must not be taken");

    assert_eq!((refused.code(), refused.detail()), (FLEET_STALE, TAG_STALE));
    assert_eq!(refused.etag(), Some(settled.etag().as_str()));
    assert_eq!(reread(&lane, &settled).await.cron, "0 3 * * *");
}

#[tokio::test]
#[ignore = "needs the lane's Postgres and NATS"]
async fn an_edit_to_a_one_off_recounts_its_instant_from_the_edit() {
    let lane = CronLane::open().await;
    let fleet = lane.fleet_id();
    let creator = CronLane::token();
    let created = lane
        .store
        .create(
            &lane.workspace_id(),
            NewSchedule {
                fleet: &fleet,
                source: Source::Fleet,
                provider_schedule_id: None,
                cron: ONCE_CRON,
                timezone: "UTC",
                message: "check the deploy",
                once: true,
            },
            &creator,
            SEED_AT,
        )
        .await
        .expect("the lane's Postgres must answer")
        .expect("the one-off is admitted");
    let settled: Schedule = lane
        .store
        .finalize_synced(&created, &creator, None)
        .await
        .expect("the lane's Postgres must answer")
        .expect("the creator's own finalize lands");

    let edited = edit(&lane, &settled, MOVED_CRON)
        .await
        .expect("an unheld one-off takes an edit");

    let fire_at = edited.fire_at.expect("an edited one-off keeps an instant");
    assert!(
        fire_at > edited.updated_at,
        "the instant is counted from the edit's own stamp"
    );
    let civil = fire_at.to_zoned_datetime(TimeZone::UTC);
    assert_eq!(
        (civil.month(), civil.day(), civil.hour(), civil.minute()),
        (3, 15, 9, 10),
        "the instant is the MOVED minute, not the one it was created for"
    );
}
