//! `manage_process` over live sessions and retained exit records.

use std::sync::Arc;

use guffbolt::tools::process::sessions::{ProcessEvent as SessionEvent, ProcessExitKind};

use super::*;

async fn manage(tools: &Tools<ContextTool<'_>>, arguments: Value) -> ToolOutput {
    call(tools, "manage_process", arguments).await
}

#[tokio::test(start_paused = true)]
async fn manage_process_reports_missing_arguments_and_unknown_ids() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);

    let cases = [
        (
            json!({"action": "status"}),
            "process_id is required for status",
        ),
        (
            json!({"action": "send_input"}),
            "process_id is required for send_input",
        ),
        (
            json!({"action": "send_input", "process_id": 1}),
            "input is required for send_input",
        ),
        (json!({"action": "kill"}), "process_id is required for kill"),
    ];
    for (arguments, message) in cases {
        let output = manage(&tools, arguments).await;
        assert_eq!(output.error_code, Some(code::INVALID_ARGUMENTS));
        assert_eq!(output.text, format!("[invalid_arguments] {message}"));
    }

    for arguments in [
        json!({"action": "status", "process_id": 9}),
        json!({"action": "send_input", "process_id": 9, "input": "x"}),
        json!({"action": "kill", "process_id": 9}),
    ] {
        let output = manage(&tools, arguments).await;
        assert_eq!(output.error_code, Some(code::SESSION_NOT_FOUND));
        assert_eq!(output.text, "[session_not_found] process 9 was not found");
    }

    assert!(lock(&fake.killed).is_empty());
    assert!(lock(&fake.written).is_empty());
}

#[tokio::test(start_paused = true)]
async fn manage_process_lists_and_writes_to_a_live_job_and_preserves_its_exit_tail() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    let opened = call(
        &tools,
        "run_command",
        json!({"command_line": "reader", "wait_ms_before_async": 25, "notification_timeout_ms": 50}),
    )
    .await;
    assert!(opened.text.contains("process_id 1"));

    let listed = manage(&tools, json!({"action": "list"})).await;
    let list: Value = serde_json::from_str(&listed.text).expect("process list");
    let process = list
        .get("processes")
        .and_then(Value::as_array)
        .expect("a process array");
    assert_eq!(process.len(), 1);
    let job = process.first().expect("tracked process");
    assert_eq!(job.get("process_id").and_then(Value::as_u64), Some(1));
    assert_eq!(
        job.get("command_line").and_then(Value::as_str),
        Some("reader")
    );
    assert_eq!(job.get("status").and_then(Value::as_str), Some("running"));
    assert!(job.get("output_tail").is_none());

    let status = json!({"action": "status", "process_id": 1});
    let first = manage(&tools, status.clone()).await;
    let first: Value = serde_json::from_str(&first.text).expect("running status");
    assert!(first.get("hint").is_none());
    let second = manage(&tools, status.clone()).await;
    let second: Value = serde_json::from_str(&second.text).expect("running status");
    assert!(
        second
            .get("hint")
            .and_then(Value::as_str)
            .is_some_and(|hint| hint.contains("Stop polling"))
    );

    let sent = manage(
        &tools,
        json!({"action": "send_input", "process_id": 1, "input": "é\n"}),
    )
    .await;
    assert_eq!(sent.text, "Sent 3 bytes to process 1");
    assert_eq!(sent.error_code, None);
    assert_eq!(
        *lock(&fake.written),
        [(1, Bytes::from_static("é\n".as_bytes()))]
    );
    fake.say(1, "partial output\n");
    let stalled = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .expect("stall notification");
    assert!(
        matches!(stalled, SessionEvent::StillRunning { process_id, output_tail, .. }
        if process_id.get() == 1 && output_tail == "partial output\n")
    );
    let after_event = manage(&tools, status.clone()).await;
    let after_event: Value = serde_json::from_str(&after_event.text).expect("running status");
    assert!(after_event.get("hint").is_none());

    fake.say(1, "final output\n");
    fake.end(1, Ending::Exited(7));
    let event = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .expect("exit notification");
    assert!(matches!(
        event,
        SessionEvent::Exited {
            exit_code: Some(7),
            exit_kind: ProcessExitKind::Exited,
            ..
        }
    ));
    let exited = manage(&tools, status).await;
    assert_eq!(exited.exit_code, Some(7));
    let view: Value = serde_json::from_str(&exited.text).expect("exited status");
    assert_eq!(view.get("status").and_then(Value::as_str), Some("exited"));
    assert_eq!(view.get("exit_code").and_then(Value::as_i64), Some(7));
    assert_eq!(
        view.get("output_tail").and_then(Value::as_str),
        Some("partial output\nfinal output\n")
    );
}

// Value: protects=a check or a notice reads back as much of a command as the
// command itself would; fails_when=either has a smaller budget of its own;
// seam=the tool's answer and the pushed notices.
#[tokio::test(start_paused = true)]
async fn a_check_and_a_notice_read_back_the_same_output_budget_as_a_command() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    call(
        &tools,
        "run_command",
        json!({"command_line": "build", "wait_ms_before_async": 25, "notification_timeout_ms": 50}),
    )
    .await;
    let said = format!("{}{}", "a".repeat(5_000), "b".repeat(40_000));
    fake.output(1, Stream::Stdout, Bytes::from(said));
    let shown = format!("... 5000 earlier bytes omitted ...\n{}", "b".repeat(40_000));

    let stalled = sessions.next_event().await;
    let status = manage(&tools, json!({"action": "status", "process_id": 1})).await;
    fake.end(1, Ending::Exited(0));
    let exited = sessions.next_event().await;

    assert!(
        matches!(&stalled, SessionEvent::StillRunning { output_tail, .. } if *output_tail == shown)
    );
    let view: Value = serde_json::from_str(&status.text).expect("running status");
    assert_eq!(
        view.get("output_tail").and_then(Value::as_str),
        Some(shown.as_str())
    );
    assert!(matches!(&exited, SessionEvent::Exited { output_tail, .. } if *output_tail == shown));
}

#[tokio::test(start_paused = true)]
async fn manage_process_records_kill_once_even_when_the_environment_omits_the_ending() {
    for leave_killed_open in [false, true] {
        let fake = Fake {
            leave_killed_open,
            grace: Duration::from_millis(10),
            ..Fake::default()
        };
        let observed = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&observed);
        let sessions = Sessions::default().with_exit_observer(Arc::new(move |daemon, kind| {
            lock(&captured).push((daemon, kind));
        }));
        let tools = tools(&fake, &sessions, None);
        let opened = call(
            &tools,
            "run_command",
            json!({"command_line": "job", "wait_ms_before_async": 25}),
        )
        .await;
        assert!(opened.text.contains("process_id 1"));
        let kill = json!({"action": "kill", "process_id": 1});

        let killed = manage(&tools, kill.clone()).await;

        assert_eq!(killed.text, "Killed process 1");
        assert_eq!(killed.error_code, None);
        let events = sessions.drain_events();
        assert!(matches!(events.as_slice(), [SessionEvent::Exited {
            process_id, daemon: false, exit_kind: ProcessExitKind::Killed,
            exit_code: Some(137), ending: Ending::Signaled(9), ..
        }] if process_id.get() == 1));
        assert_eq!(*lock(&observed), [(false, ProcessExitKind::Killed)]);
        assert!(sessions.is_quiescent());
        let retired = sessions
            .status(ProcessId::new(1), 32)
            .expect("record retained");
        assert_eq!(retired.exit_kind, Some(ProcessExitKind::Killed));
        let status = manage(&tools, json!({"action": "status", "process_id": 1})).await;
        let view: Value = serde_json::from_str(&status.text).expect("status after kill");
        assert_eq!(view.get("status").and_then(Value::as_str), Some("killed"));
        assert_eq!(status.exit_code, Some(137));

        fake.end(1, Ending::Exited(0));
        tokio::task::yield_now().await;
        let repeated = manage(&tools, kill).await;
        assert_eq!(repeated.error_code, Some(code::SESSION_NOT_FOUND));
        assert!(repeated.text.contains("process has already exited"));
        assert_eq!(sessions.drain_events(), []);
        assert_eq!(*lock(&observed), [(false, ProcessExitKind::Killed)]);
        assert_eq!(*lock(&fake.killed), [1]);
    }
}

#[tokio::test(start_paused = true)]
async fn manage_process_reports_kill_refusals_and_retains_the_session() {
    let cases = [
        (
            EnvErrorKind::UnknownProcess,
            code::SESSION_NOT_FOUND,
            "process has already exited",
        ),
        (
            EnvErrorKind::Unavailable,
            code::SANDBOX_UNAVAILABLE,
            "the fake refused the kill",
        ),
    ];
    for (kind, expected_code, message) in cases {
        let fake = Fake {
            refuse_kill: Some(kind),
            ..Fake::default()
        };
        let sessions = Sessions::default();
        let tools = tools(&fake, &sessions, None);
        let opened = call(
            &tools,
            "run_command",
            json!({"command_line": "job", "wait_ms_before_async": 25}),
        )
        .await;
        assert!(opened.text.contains("process_id 1"));

        let output = manage(&tools, json!({"action": "kill", "process_id": 1})).await;

        assert_eq!(output.error_code, Some(expected_code));
        assert!(output.text.contains(message), "{}", output.text);
        assert_eq!(sessions.is_running(ProcessId::new(1)), Some(true));
        assert_eq!(*lock(&fake.killed), [1]);
        assert_eq!(sessions.drain_events(), []);

        fake.end(1, Ending::Exited(0));
        tokio::time::sleep(Duration::from_secs(1)).await;
        let record = sessions.status(ProcessId::new(1), 0).expect("retained");
        assert_eq!(
            record.exit_kind,
            Some(ProcessExitKind::Exited),
            "no kill was done, so it ended by itself"
        );
    }
}

/// The environment accepted the kill, and the call was dropped while it waited
/// to hear the end: however the end is told later, the command was killed.
#[tokio::test(start_paused = true)]
async fn a_kill_call_dropped_after_the_kill_was_accepted_still_reads_as_killed() {
    let fake = Fake {
        leave_killed_open: true,
        grace: Duration::from_secs(5),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    let command = json!({"command_line": "job", "wait_ms_before_async": 25});
    let opened = call(&tools, "run_command", command).await;
    assert!(opened.text.contains("process_id 1"));

    let kill = manage(&tools, json!({"action": "kill", "process_id": 1}));
    let dropped = tokio::time::timeout(Duration::from_secs(1), kill).await;
    assert!(dropped.is_err(), "it was still waiting for the end");
    fake.end(1, Ending::Exited(0));
    tokio::time::sleep(Duration::from_secs(1)).await;

    let record = sessions.status(ProcessId::new(1), 0).expect("retained");
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Killed));
}
