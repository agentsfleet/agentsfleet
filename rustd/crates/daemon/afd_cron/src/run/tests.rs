#![expect(
    clippy::panic,
    reason = "fixed test fixtures fail loudly when their contract changes"
)]

use af_core::id::Uuid7;
use afd_api_wire::schedule::RunState;
use jiff::Timestamp;

use super::{describe, upcoming};
use crate::model::{DesiredStatus, Schedule, Source};

/// 2026-03-15T09:04:30Z.
const NOW: Timestamp = Timestamp::constant(1_773_565_470, 0);
/// 2026-03-15T09:05:00Z, the next minute after [`NOW`].
const NEXT_MINUTE: Timestamp = Timestamp::constant(1_773_565_500, 0);
/// 2026-03-15T09:04:00Z, a minute already behind [`NOW`].
const PASSED: Timestamp = Timestamp::constant(1_773_565_440, 0);

fn schedule(desired: DesiredStatus, cron: &str, next_fire_at: Option<Timestamp>) -> Schedule {
    let id = Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0bb010")
        .unwrap_or_else(|error| panic!("fixture id is canonical: {error}"));
    Schedule {
        schedule_id: id.clone(),
        fleet_id: id,
        source: Source::Api,
        cron: cron.to_owned(),
        timezone: "UTC".to_owned(),
        message: "Run the fixture.".to_owned(),
        once: false,
        exact_timing: false,
        max_iterations: None,
        daemon: true,
        desired_status: desired,
        resource_version: 1,
        created_at: NOW,
        updated_at: NOW,
        next_fire_at,
    }
}

fn one_off(next_fire_at: Option<Timestamp>) -> Schedule {
    Schedule {
        once: true,
        ..schedule(DesiredStatus::Active, "5 9 15 3 *", next_fire_at)
    }
}

#[test]
fn active_and_paused_read_clean_run_states() {
    assert_eq!(
        upcoming(&schedule(DesiredStatus::Active, "* * * * *", None), NOW),
        (RunState::Scheduled, Some(NEXT_MINUTE))
    );
    assert_eq!(
        upcoming(
            &schedule(DesiredStatus::Active, "* * * * *", Some(NEXT_MINUTE)),
            NOW
        ),
        (RunState::Scheduled, Some(NEXT_MINUTE))
    );
    assert_eq!(
        upcoming(
            &schedule(DesiredStatus::Paused, "* * * * *", Some(NEXT_MINUTE)),
            NOW
        ),
        (RunState::Paused, None)
    );
}

#[test]
fn a_one_off_runs_at_its_stored_instant_and_not_after_it() {
    for (fire_at, expected) in [
        (Some(NEXT_MINUTE), (RunState::Scheduled, Some(NEXT_MINUTE))),
        (Some(PASSED), (RunState::NextRunUnavailable, None)),
        (Some(NOW), (RunState::NextRunUnavailable, None)),
        (None, (RunState::NextRunUnavailable, None)),
    ] {
        assert_eq!(upcoming(&one_off(fire_at), NOW), expected);
    }
}

#[test]
fn a_capped_schedule_without_an_armed_timer_has_no_next_run() {
    let exhausted = Schedule {
        max_iterations: Some(1),
        ..schedule(DesiredStatus::Active, "* * * * *", None)
    };
    assert_eq!(
        upcoming(&exhausted, NOW),
        (RunState::NextRunUnavailable, None)
    );
}

#[test]
fn a_recurring_expression_with_no_future_match_has_no_next_run() {
    let impossible = schedule(DesiredStatus::Active, "0 0 30 2 *", None);
    assert_eq!(
        upcoming(&impossible, NOW),
        (RunState::NextRunUnavailable, None)
    );
}

#[test]
fn a_description_names_the_expression_in_words_and_its_zone() {
    assert_eq!(
        describe("*/15 * * * *", "Asia/Kolkata"),
        "Every 15 minutes (Asia/Kolkata)"
    );
    assert_eq!(describe("@once", "Asia/Kolkata"), "One-time (Asia/Kolkata)");
    assert_eq!(describe("not a cron", "UTC"), "not a cron (UTC)");
}

#[test]
fn a_time_in_the_midnight_hour_keeps_its_minute() {
    for (cron, words) in [
        ("30 0 * * *", "At 12:30 AM"),
        ("5 0 * * *", "At 12:05 AM"),
        ("0 0 * * *", "At 12:00 AM"),
        ("30 9 * * *", "At 9:30 AM"),
    ] {
        let described = describe(cron, "UTC");
        assert!(described.starts_with(words), "{cron}: {described}");
    }
}
