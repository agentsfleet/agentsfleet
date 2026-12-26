//! The local scheduler: timers and recurring crons kept in a file, handed over
//! once each when due, retiring one-shot and exhausted recurring timers cleanly.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test module: a failed precondition or a missing key should fail the test loudly"
)]

use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use serde_json::Value;

use super::{LocalScheduler, Scheduler, TimerCondition, TimerRequest};
use crate::CallRef;
use crate::tools::code;

/// The run whose calls these are.
const RUN: &str = "run-1";

fn call(id: &str) -> CallRef {
    CallRef {
        step: 1,
        index: 0,
        call_id: id.to_owned(),
    }
}

fn daily(timezone: &str, max_iterations: Option<u32>) -> TimerRequest<'_> {
    TimerRequest {
        run_id: RUN,
        prompt: "daily check",
        duration_seconds: None,
        timer_condition: None,
        cancel_sender_id: None,
        cron_expression: Some("0 9 * * *"),
        timezone: Some(timezone),
        exact_timing: false,
        max_iterations,
        persistent: false,
    }
}

fn one_shot(duration_seconds: u64) -> TimerRequest<'static> {
    TimerRequest {
        run_id: RUN,
        prompt: "check deploy",
        duration_seconds: Some(duration_seconds),
        timer_condition: Some(TimerCondition::Any),
        cancel_sender_id: None,
        cron_expression: None,
        timezone: None,
        exact_timing: false,
        max_iterations: None,
        persistent: false,
    }
}

fn read(answer: &str) -> Value {
    serde_json::from_str(answer).expect("the scheduler answers JSON")
}

fn fire_at_of(answer: &Value) -> Timestamp {
    answer["fire_at"]
        .as_str()
        .expect("a fire_at instant")
        .parse()
        .expect("an RFC 3339 instant")
}

fn after(moment: Timestamp, span: Duration) -> SystemTime {
    let later = moment.saturating_add(span).expect("in range");
    SystemTime::try_from(later).expect("a system time")
}

#[tokio::test]
async fn an_expression_is_read_in_its_zone_and_bounded_cron_retires() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");

    let answer = read(
        &scheduler
            .create(&call("c-1"), daily("Asia/Kolkata", Some(1)))
            .await
            .expect("valid"),
    );

    let next = fire_at_of(&answer);
    assert!(
        next.to_string().ends_with("T03:30:00Z"),
        "09:00 in Kolkata is 03:30 UTC: {next}"
    );
    assert_eq!(answer["timezone"], "Asia/Kolkata");

    let due = scheduler.due(after(next, Duration::ZERO)).expect("written");
    let listed = read(&scheduler.list(None).await.expect("a list"));

    assert_eq!(due.len(), 1);
    assert_eq!(
        listed["timers"],
        Value::Array(Vec::new()),
        "retired after 1 fire"
    );
}

#[tokio::test]
async fn one_shot_retires_after_fire_and_cancel_removes_active_timer() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");

    let first = read(
        &scheduler
            .create(&call("c-1"), one_shot(10))
            .await
            .expect("valid one-shot"),
    );
    let retried = read(
        &scheduler
            .create(&call("c-1"), one_shot(10))
            .await
            .expect("idempotent retry"),
    );
    assert_eq!(first, retried);

    let second = read(
        &scheduler
            .create(&call("c-2"), one_shot(60))
            .await
            .expect("second one-shot"),
    );
    let second_id = second["timer_id"].as_str().expect("id");
    let _ = scheduler
        .cancel(&call("c-3"), second_id)
        .await
        .expect("cancel known");
    let missing = scheduler.cancel(&call("c-4"), second_id).await;
    assert_eq!(
        missing.err().map(|refusal| refusal.code),
        Some(code::SCHEDULE_NOT_FOUND)
    );

    let due = scheduler
        .due(after(fire_at_of(&first), Duration::from_secs(1)))
        .expect("written");
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, first["timer_id"].as_str().expect("id"));
    let listed = read(&scheduler.list(None).await.expect("a list"));
    assert_eq!(listed["timers"], Value::Array(Vec::new()));
}

#[tokio::test]
async fn the_local_scheduler_rejects_an_ambiguous_timer_without_arming_it() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    let ambiguous = TimerRequest {
        run_id: RUN,
        duration_seconds: Some(10),
        ..daily("UTC", None)
    };

    let refusal = scheduler
        .create(&call("c-1"), ambiguous)
        .await
        .expect_err("a timer cannot be both one-shot and recurring");

    assert_eq!(refusal.code, code::INVALID_ARGUMENTS);
    let listed = read(&scheduler.list(None).await.expect("a list"));
    assert_eq!(listed["timers"], Value::Array(Vec::new()));
}

#[test]
fn cron_rejects_a_date_that_never_occurs_and_one_beyond_the_calendar() {
    let cases = [
        (
            "0 0 31 2 *",
            "2026-01-01T00:00:00Z".parse().expect("a timestamp"),
        ),
        ("0 0 1 1 *", Timestamp::MAX),
    ];
    for (cron, from) in cases {
        let refusal = super::moment::next_after(cron, "UTC", from, None)
            .expect_err("there is no representable next date");

        assert_eq!(refusal.code, code::INVALID_ARGUMENTS);
        assert_eq!(refusal.detail, "cron never matches a moment");
    }
}

#[tokio::test]
async fn an_unrepresentable_next_fire_keeps_the_due_timers_in_place() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    scheduler
        .create(&call("c-1"), one_shot(30))
        .await
        .expect("a valid timer");
    scheduler
        .create(&call("c-2"), daily("UTC", None))
        .await
        .expect("a valid cron");
    let before = scheduler.list(None).await.expect("scheduled timers");
    let latest = SystemTime::try_from(Timestamp::MAX).expect("a system time");

    let failure = scheduler.due(latest).expect_err("no next cron date fits");

    assert_eq!(failure.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(failure.to_string(), "cron never matches a moment");
    assert_eq!(
        scheduler.list(None).await.expect("unchanged timers"),
        before
    );
    drop(scheduler);
    let reopened = LocalScheduler::open(directory.path()).expect("saved timers");
    assert_eq!(
        reopened.list(None).await.expect("unchanged saved timers"),
        before
    );
}

#[test]
fn a_repeated_hour_answers_the_later_moment_never_one_at_or_before_from() {
    // 06:00Z is 01:00 on the second pass of New York's repeated hour, so the
    // next quarter is 01:15 at the later offset (06:15Z), never 05:15Z.
    let second_pass: Timestamp = "2026-11-01T06:00:00Z".parse().expect("a timestamp");
    let expected: Timestamp = "2026-11-01T06:15:00Z".parse().expect("a timestamp");

    let next = super::moment::next_after("*/15 * * * *", "America/New_York", second_pass, None);

    assert_eq!(next, Ok(expected));
}

#[test]
fn a_clock_time_that_fired_is_not_due_again_when_the_clock_goes_back_over_it() {
    // 05:30Z is 01:30 in New York before its clocks go back; 06:05Z is 01:05
    // after they did, with 01:30 still to come a second time at 06:30Z.
    let fired: Timestamp = "2026-11-01T05:30:00Z".parse().expect("a timestamp");
    let polled: Timestamp = "2026-11-01T06:05:00Z".parse().expect("a timestamp");
    for (cron, expected) in [
        ("30 1 * * *", "2026-11-02T06:30:00Z"),
        ("*/15 * * * *", "2026-11-01T06:45:00Z"),
    ] {
        let next = super::moment::next_after(cron, "America/New_York", polled, Some(fired));

        assert_eq!(next, Ok(expected.parse().expect("a timestamp")), "{cron}");
    }
}

#[test]
fn a_skipped_hour_answers_the_moment_after_the_gap() {
    // 02:30 does not exist in New York on the day its clocks go forward; the
    // moment that stands for it is 03:30 at the new offset (07:30Z).
    let before_the_gap: Timestamp = "2026-03-08T06:00:00Z".parse().expect("a timestamp");
    let expected: Timestamp = "2026-03-08T07:30:00Z".parse().expect("a timestamp");

    let next = super::moment::next_after("30 2 8 3 *", "America/New_York", before_the_gap, None);

    assert_eq!(next, Ok(expected));
}

#[tokio::test]
async fn a_cron_polled_inside_a_repeated_hour_is_due_once_and_moves_past_the_poll() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let book = serde_json::json!({"next_id": 1, "timers": [{
        "id": "timer-1", "timer_type": "cron", "prompt": "x", "fire_at": "2026-11-01T06:00:00Z",
        "cancel_condition": "never", "cancel_sender_id": null,
        "cron_expression": "*/10 * * * *", "timezone": "America/New_York",
        "exact_timing": false, "max_iterations": null, "fired_count": 0, "persistent": false,
        "run_id": "run-1", "added_by": {"step": 1, "index": 0, "call_id": "c"}
    }]});
    std::fs::write(directory.path().join("schedules.json"), book.to_string()).expect("written");
    let scheduler = LocalScheduler::open(directory.path()).expect("the file reads");
    let poll: Timestamp = "2026-11-01T06:05:00Z".parse().expect("a timestamp");

    let first = scheduler.due(after(poll, Duration::ZERO)).expect("written");
    let again = scheduler.due(after(poll, Duration::ZERO)).expect("read");
    let listed = read(&scheduler.list(None).await.expect("a list"));

    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(again, Vec::new(), "the same poll hands it over once");
    assert_eq!(
        fire_at_of(&listed["timers"][0]).to_string(),
        "2026-11-01T06:10:00Z"
    );
}

/// Calls are numbered within their run, so the first call of a later run can
/// look like the first of an earlier one. It is a new request, and one from the
/// same run is a retry.
#[tokio::test]
async fn the_same_call_of_another_run_arms_a_timer_of_its_own() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    let later = TimerRequest {
        run_id: "run-2",
        ..one_shot(60)
    };

    for request in [one_shot(60), one_shot(60), later] {
        scheduler
            .create(&call("call-1"), request)
            .await
            .expect("armed");
    }

    let listed = read(&scheduler.list(None).await.expect("listed"));
    let timers = listed["timers"].as_array().expect("timers").len();
    assert_eq!(timers, 2, "one for each run");
}

/// A timer told to wake early on a reply is done once the reply arrives, or its
/// work would run again when it fires. One told never to stays.
#[tokio::test]
async fn a_message_retires_the_timers_that_waited_for_one() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    let from_ada = TimerRequest {
        timer_condition: Some(TimerCondition::Sender),
        cancel_sender_id: Some("ada"),
        ..one_shot(60)
    };
    let fixed = TimerRequest {
        timer_condition: None,
        ..one_shot(60)
    };
    for (id, request) in [("any", one_shot(60)), ("ada", from_ada), ("fixed", fixed)] {
        scheduler.create(&call(id), request).await.expect("armed");
    }

    let left = async || {
        let listed = read(&scheduler.list(None).await.expect("listed"));
        listed["timers"].as_array().expect("timers").len()
    };
    scheduler.message_arrived(Some("grace")).expect("saved");
    assert_eq!(left().await, 2, "any message wakes the first");
    scheduler.message_arrived(None).expect("saved");
    assert_eq!(left().await, 2, "nobody named is not ada");
    scheduler.message_arrived(Some("ada")).expect("saved");
    assert_eq!(left().await, 1);

    drop(scheduler);
    let reopened = LocalScheduler::open(directory.path()).expect("reopens");
    let kept = read(&reopened.list(None).await.expect("listed"));
    assert_eq!(kept["timers"][0]["cancel_condition"], "never", "{kept}");
}
