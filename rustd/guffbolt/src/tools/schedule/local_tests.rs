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

use super::{Due, LocalScheduler, Scheduler, TimerCondition, TimerRequest};
use crate::CallRef;
use crate::tools::code;

fn call(id: &str) -> CallRef {
    CallRef {
        step: 1,
        index: 0,
        call_id: id.to_owned(),
    }
}

fn daily<'a>(timezone: &'a str, max_iterations: Option<u32>) -> TimerRequest<'a> {
    TimerRequest {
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
async fn local_scheduler_returns_a_due_cron_after_reopening() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let added = {
        let scheduler = LocalScheduler::open(directory.path()).expect("an empty directory opens");
        let answer = scheduler
            .create(&call("c-1"), daily("UTC", None))
            .await
            .expect("a valid cron");
        read(&answer)
    };
    let next = fire_at_of(&added);
    let past = after(next, Duration::from_secs(60));

    let reopened = LocalScheduler::open(directory.path()).expect("the kept file opens");
    let due = reopened.due(past).expect("the file is written through");
    let again = reopened.due(past).expect("nothing more is due");
    let third = LocalScheduler::open(directory.path()).expect("the kept file opens");

    assert_eq!(
        due,
        [Due {
            id: added["timer_id"].as_str().expect("an id").to_owned(),
            message: "daily check".to_owned(),
            at: SystemTime::try_from(next).expect("a system time"),
        }]
    );
    assert_eq!(again, [], "the cron is handed over once");
    assert_eq!(third.due(past).expect("readable"), [], "the fire was kept");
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
    let listed = read(&scheduler.list().await.expect("a list"));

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
    let listed = read(&scheduler.list().await.expect("a list"));
    assert_eq!(listed["timers"], Value::Array(Vec::new()));
}
