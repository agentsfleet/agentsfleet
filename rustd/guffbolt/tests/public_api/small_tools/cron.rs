//! Unified `schedule` tool over a `LocalScheduler`.

use super::*;

#[tokio::test]
async fn schedule_arms_one_shot_timer_and_refuses_invalid_inputs() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    let tools = built(Tools::builder().with_scheduler(&scheduler), &["schedule"]);

    let added = run(
        &tools,
        "schedule",
        json!({"duration_seconds": 120, "prompt": "check again", "timer_condition": "any"}),
        None,
    )
    .await;
    assert!(added.yields_turn(), "one-shot timers yield by default");

    let zero = run(
        &tools,
        "schedule",
        json!({"duration_seconds": 0, "prompt": "x"}),
        None,
    )
    .await;
    let missing_sender = run(
        &tools,
        "schedule",
        json!({"duration_seconds": 10, "prompt": "x", "timer_condition": "sender"}),
        None,
    )
    .await;
    let listed = run(&tools, "schedule", json!({"action": "list"}), None).await;

    let added: Value = serde_json::from_str(&added.text).expect("JSON");
    assert_eq!(at(&added, "/timer_type"), "one_shot");
    assert_eq!(at(&added, "/prompt"), "check again");
    assert_eq!(at(&added, "/cancel_condition"), "any");
    assert_eq!(
        zero.text,
        "[invalid_arguments] duration_seconds must be between 1 and 31536000"
    );
    assert_eq!(
        missing_sender.text,
        "[invalid_arguments] cancel_sender_id is required when timer_condition is sender"
    );
    let listed: Value = serde_json::from_str(&listed.text).expect("JSON");
    assert_eq!(at(&listed, "/timers").as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn schedule_arms_idempotently_lists_and_cancels_recurring_cron() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    let tools = built(Tools::builder().with_scheduler(&scheduler), &["schedule"]);
    let weekly = json!({
        "cron_expression": "0 9 * * 1",
        "timezone": "Asia/Kolkata",
        "prompt": "standup",
        "max_iterations": 3
    });

    let added = run(&tools, "schedule", weekly, None).await;
    let again = run(
        &tools,
        "schedule",
        json!({"cron_expression": "0 9 * * 1", "prompt": "x"}),
        None,
    )
    .await;
    let removed = run(
        &tools,
        "schedule",
        json!({"action": "cancel", "timer_id": "timer-1"}),
        None,
    )
    .await;
    let gone = run(
        &tools,
        "schedule",
        json!({"action": "cancel", "timer_id": "timer-1"}),
        None,
    )
    .await;

    let added_json: Value = serde_json::from_str(&added.text).expect("JSON");
    assert!(
        !added.yields_turn(),
        "recurring crons stay awake by default"
    );
    assert_eq!(at(&added_json, "/timer_id"), "timer-1");
    assert_eq!(at(&added_json, "/timezone"), "Asia/Kolkata");
    assert_eq!(at(&added_json, "/max_iterations"), 3);
    assert_eq!(
        again.text,
        added_json.to_string(),
        "a retried call adds nothing twice"
    );
    assert_eq!(removed.text, "done");
    assert_eq!(
        gone.text,
        "[schedule_not_found] no timer has the id timer-1"
    );
}

#[tokio::test]
async fn a_change_the_scheduler_cannot_save_is_refused_and_not_kept() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let scheduler = LocalScheduler::open(directory.path()).expect("opens");
    std::fs::create_dir(directory.path().join("schedules.json.partial"))
        .expect("a directory in the way");
    let tools = built(Tools::builder().with_scheduler(&scheduler), &["schedule"]);

    let refused = run(
        &tools,
        "schedule",
        json!({"cron_expression": "0 9 * * *", "prompt": "x"}),
        None,
    )
    .await;
    let listed = run(&tools, "schedule", json!({"action": "list"}), None).await;

    assert_eq!(refused.error_code, Some(code::SCHEDULE_UNSAVED));
    assert_eq!(listed.text, r#"{"timers":[]}"#);
}

#[test]
fn a_scheduler_whose_file_is_unreadable_refuses_to_open() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    std::fs::create_dir(directory.path().join("schedules.json"))
        .expect("a directory where the file goes");

    let refused = LocalScheduler::open(directory.path()).expect_err("a directory is no file");

    assert_ne!(refused.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn due_refuses_a_kept_timer_whose_expression_no_longer_reads() {
    let directory = tempfile::tempdir().expect("a scratch directory");
    let book = json!({"next_id": 1, "timers": [{
        "id": "timer-1", "timer_type": "cron", "prompt": "x", "fire_at": "2026-01-01T09:00:00Z",
        "cancel_condition": "never", "cancel_sender_id": null,
        "cron_expression": "not a cron", "timezone": "UTC",
        "exact_timing": false, "max_iterations": null, "fired_count": 0, "persistent": false,
        "run_id": "run-1", "added_by": {"step": 1, "index": 0, "call_id": "c"}
    }]});
    std::fs::write(directory.path().join("schedules.json"), book.to_string()).expect("written");
    let scheduler = LocalScheduler::open(directory.path()).expect("the file reads");

    let refused = scheduler
        .due(SystemTime::UNIX_EPOCH + crate::schedule::FAR)
        .expect_err("unreadable");

    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert!(
        refused.to_string().starts_with("cron must be five fields"),
        "{refused}"
    );
}

#[test]
fn every_backend_has_the_name_a_refusal_reads() {
    let names: Vec<String> = [
        Backend::Env,
        Backend::Sessions,
        Backend::Outbound,
        Backend::Memory,
        Backend::Scheduler,
        Backend::Channel,
        Backend::Notifier,
        Backend::Agents,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();

    assert_eq!(
        names,
        [
            "env",
            "sessions",
            "outbound",
            "memory",
            "scheduler",
            "channel",
            "notifier",
            "agents"
        ]
    );
}
