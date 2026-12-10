#![expect(
    clippy::expect_used,
    reason = "unit tests: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::ScheduleRow;
use crate::model::{DesiredStatus, Source};

const CREATED: Timestamp = Timestamp::constant(1_760_000_000, 0);
const UPDATED: Timestamp = Timestamp::constant(1_760_000_060, 0);
const FIRE_AT: Timestamp = Timestamp::constant(1_760_003_600, 0);
const SCHEDULE_ID: &str = "0195b4ba-8d3a-7f13-8abc-2b3e1e0bb010";
const FLEET_ID: &str = "0195b4ba-8d3a-7f13-8abc-2b3e1e0bb011";

fn id(text: &str) -> Uuid7 {
    Uuid7::parse(text).expect("a canonical UUIDv7")
}

fn row() -> ScheduleRow {
    ScheduleRow {
        id: id(SCHEDULE_ID),
        fleet_id: id(FLEET_ID),
        source: Source::Fleet.as_str().to_owned(),
        cron_expression: "5 9 15 3 *".to_owned(),
        timezone: "UTC".to_owned(),
        message: "run the nightly repair".to_owned(),
        once: true,
        exact_timing: false,
        max_iterations: Some(3),
        daemon: true,
        desired_status: DesiredStatus::Active.as_str().to_owned(),
        resource_version: 1,
        created_at: CREATED,
        updated_at: UPDATED,
        next_fire_at: Some(FIRE_AT.to_sqlx()),
    }
}

#[test]
fn a_readable_row_keeps_its_instants_and_options() {
    let schedule = row().parse().expect("a readable row");
    assert_eq!(schedule.schedule_id.as_str(), SCHEDULE_ID);
    assert_eq!(schedule.created_at, CREATED);
    assert_eq!(schedule.updated_at, UPDATED);
    assert_eq!(schedule.next_fire_at, Some(FIRE_AT));
    assert_eq!(schedule.max_iterations, Some(3));
    assert!(!schedule.exact_timing);
    assert!(schedule.daemon);
}

#[test]
fn a_word_this_build_does_not_know_is_refused_rather_than_defaulted() {
    let mut stored = row();
    stored.desired_status = "archived".to_owned();
    let refused = stored.parse().expect_err("an unknown intent");
    assert!(refused.to_string().contains("desired_status"), "{refused}");
}

#[test]
fn a_trigger_source_is_refused_on_its_column() {
    let mut stored = row();
    stored.source = "trigger".to_owned();
    let refused = stored.parse().expect_err("a retired source");
    assert!(refused.to_string().contains("source"), "{refused}");
}

#[test]
fn an_unset_next_fire_instant_reads_as_none() {
    let mut stored = row();
    stored.next_fire_at = None;
    let schedule = stored.parse().expect("a paused row");
    assert_eq!(schedule.next_fire_at, None);
}
