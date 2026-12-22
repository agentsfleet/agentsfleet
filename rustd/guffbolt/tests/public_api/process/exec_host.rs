//! `run_command` and `manage_process` on this host.

use std::sync::Arc;

use guffbolt::tools::process::{ProcessEvent as BgEvent, ProcessExitKind};

use super::*;

/// A fast command finishes within `wait_ms_before_async`, returns inline,
/// and leaves zero background sessions.
#[cfg(unix)]
#[tokio::test]
async fn run_command_answers_a_quick_command_inline_and_keeps_no_session() {
    let (_directory, env) = local();
    let sessions = Sessions::default();
    let tools = tools(&env, &sessions, None);

    let output = call(
        &tools,
        "run_command",
        json!({"command_line": "printf done", "wait_ms_before_async": 500}),
    )
    .await;
    let after = call(
        &tools,
        "manage_process",
        json!({"action": "status", "process_id": 1}),
    )
    .await;

    assert_eq!(output.text, "done");
    assert_eq!((output.exit_code, output.error_code), (Some(0), None));
    assert!(sessions.is_quiescent());
    assert_eq!(after.error_code, Some(code::SESSION_NOT_FOUND));
}

/// A slow command auto-backgrounds, pushes `StillRunning` then `Exited`, and a
/// `daemon = true` command suppresses stall alerts while keeping `is_quiescent()`
/// true for mid-run checkpoints and recording `migrated` on `close_all`.
#[cfg(unix)]
#[tokio::test]
async fn test_command_auto_backgrounds_events_and_daemon_migrate_notice() {
    let (_directory, env) = local();
    let observed = Arc::new(Mutex::new(Vec::<(bool, ProcessExitKind)>::new()));
    let sink = Arc::clone(&observed);
    let sessions = Sessions::default().with_exit_observer(Arc::new(move |daemon, kind| {
        lock(&sink).push((daemon, kind));
    }));
    let tools = tools(&env, &sessions, None);

    // 1. Fast command (~50ms with 500ms wait) returns inline.
    let fast = call(
        &tools,
        "run_command",
        json!({"command_line": "sleep 0.05; printf fast", "wait_ms_before_async": 500}),
    )
    .await;
    assert_eq!(fast.text, "fast");
    assert_eq!(fast.exit_code, Some(0));
    assert!(sessions.is_quiescent());
    assert_eq!(sessions.drain_events(), []);

    // 2. Slow silent command (~300ms with 50ms wait, 100ms notification timeout)
    // auto-backgrounds, emits StillRunning, then Exited with exit code and tail.
    let slow = call(
        &tools,
        "run_command",
        json!({
            "command_line": "sleep 0.3; printf tail-done",
            "wait_ms_before_async": 50,
            "notification_timeout_ms": 100
        }),
    )
    .await;
    assert!(slow.text.contains("process_id 2"), "{}", slow.text);
    assert!(!sessions.is_quiescent());
    assert!(sessions.has_active_ephemeral());

    let first_event = tokio::time::timeout(Duration::from_secs(3), sessions.next_event())
        .await
        .expect("StillRunning arrives");
    assert!(
        matches!(first_event, BgEvent::StillRunning { process_id, .. } if process_id.get() == 2),
        "{first_event:?}"
    );
    let second_event = tokio::time::timeout(Duration::from_secs(3), sessions.next_event())
        .await
        .expect("Exited arrives");
    let BgEvent::Exited {
        process_id,
        daemon,
        exit_kind,
        exit_code,
        output_tail,
        ..
    } = second_event
    else {
        assert!(
            matches!(second_event, BgEvent::Exited { .. }),
            "expected Exited, got {second_event:?}"
        );
        return;
    };
    assert_eq!(process_id.get(), 2);
    assert!(!daemon);
    assert_eq!(exit_kind, ProcessExitKind::Exited);
    assert_eq!(exit_code, Some(0));
    assert!(output_tail.contains("tail-done"), "{output_tail}");
    assert!(sessions.is_quiescent());

    // 3. Daemon suppresses stall notifications, stays quiescent for boundary
    // checkpoints, exposes running_daemons(), and records Migrated on close_all.
    assert_daemon_suppresses_stall_and_migrates(&tools, &env, &sessions).await;
    assert_eq!(
        *lock(&observed),
        vec![
            (false, ProcessExitKind::Exited),
            (true, ProcessExitKind::Migrated),
        ]
    );
}

#[cfg(unix)]
async fn assert_daemon_suppresses_stall_and_migrates(
    tools: &Tools<ContextTool<'_>>,
    env: &LocalEnv,
    sessions: &Sessions,
) {
    let daemon_out = call(
        tools,
        "run_command",
        json!({"command_line": "sleep 30", "wait_ms_before_async": 50, "notification_timeout_ms": 50, "daemon": true}),
    )
    .await;
    assert!(
        daemon_out.text.contains("process_id 3"),
        "{}",
        daemon_out.text
    );
    assert!(
        daemon_out.text.contains("Proceed immediately")
            && !daemon_out.text.contains("Wait for ProcessEvent"),
        "daemon=true must not tell the model to wait for ProcessEvent: {}",
        daemon_out.text
    );
    assert!(
        sessions.is_quiescent(),
        "daemon must not block boundary checkpoints"
    );
    assert!(!sessions.has_active_ephemeral());
    let daemons = sessions.running_daemons();
    let daemon_rec = daemons.first().expect("daemon record");
    assert_eq!(
        (
            daemons.len(),
            daemon_rec.process_id,
            daemon_rec.command_line.as_str()
        ),
        (1, 3, "sleep 30")
    );
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        sessions.drain_events(),
        [],
        "daemon=true must suppress StillRunning stall alerts"
    );
    assert_eq!(sessions.close_all(env).await, 1);
}

/// `manage_process` feeds stdin, detects repeated status polling, kills
/// cleanly with `exit_kind = "killed"`, and refuses unknown or exited IDs.
#[cfg(unix)]
#[tokio::test]
async fn test_manage_process_rejects_unknown_id_and_exited_stdin() {
    let (_directory, env) = local();
    let observed = Arc::new(Mutex::new(Vec::<(bool, ProcessExitKind)>::new()));
    let sink = Arc::clone(&observed);
    let sessions = Sessions::default().with_exit_observer(Arc::new(move |daemon, kind| {
        lock(&sink).push((daemon, kind));
    }));
    let tools = tools(&env, &sessions, None);

    // Unknown ID refusals across status, send_input, and kill.
    for action in [
        json!({"action": "status", "process_id": 999}),
        json!({"action": "send_input", "process_id": 999, "input": "hi\n"}),
        json!({"action": "kill", "process_id": 999}),
    ] {
        let out = call(&tools, "manage_process", action).await;
        assert_eq!(
            out.error_code,
            Some(code::SESSION_NOT_FOUND),
            "{}",
            out.text
        );
        assert!(out.text.contains("999"), "{}", out.text);
    }

    // Missing required input on send_input is refused cleanly.
    let missing_input = call(
        &tools,
        "manage_process",
        json!({"action": "send_input", "process_id": 1}),
    )
    .await;
    assert_eq!(missing_input.error_code, Some(code::INVALID_ARGUMENTS));

    // Background `cat`, check repeated status wait hint, send input, then kill.
    assert_poll_hint_stdin_and_kill(&tools, &observed).await;
}

#[cfg(unix)]
async fn assert_poll_hint_stdin_and_kill(
    tools: &Tools<ContextTool<'_>>,
    observed: &Arc<Mutex<Vec<(bool, ProcessExitKind)>>>,
) {
    let opened = call(
        tools,
        "run_command",
        json!({"command_line": "cat", "wait_ms_before_async": 50}),
    )
    .await;
    assert!(opened.text.contains("process_id 1"), "{}", opened.text);

    let poll_one: Value = serde_json::from_str(
        &call(
            tools,
            "manage_process",
            json!({"action": "status", "process_id": 1}),
        )
        .await
        .text,
    )
    .expect("json status");
    assert!(poll_one.get("hint").is_none());
    let poll_two: Value = serde_json::from_str(
        &call(
            tools,
            "manage_process",
            json!({"action": "status", "process_id": 1}),
        )
        .await
        .text,
    )
    .expect("json status");
    assert!(
        poll_two
            .get("hint")
            .and_then(Value::as_str)
            .is_some_and(|h| h.contains("Stop polling")),
        "{poll_two}"
    );

    let sent = call(
        tools,
        "manage_process",
        json!({"action": "send_input", "process_id": 1, "input": "ping\n"}),
    )
    .await;
    assert_eq!(sent.error_code, None, "{}", sent.text);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let after_input: Value = serde_json::from_str(
        &call(
            tools,
            "manage_process",
            json!({"action": "status", "process_id": 1}),
        )
        .await
        .text,
    )
    .expect("json status");
    assert!(
        after_input
            .get("output_tail")
            .and_then(Value::as_str)
            .is_some_and(|t| t.contains("ping")),
        "{after_input}"
    );

    let killed = call(
        tools,
        "manage_process",
        json!({"action": "kill", "process_id": 1}),
    )
    .await;
    assert_eq!(killed.error_code, None, "{}", killed.text);
    assert_eq!(*lock(observed), vec![(false, ProcessExitKind::Killed)]);

    let late_stdin = call(
        tools,
        "manage_process",
        json!({"action": "send_input", "process_id": 1, "input": "more\n"}),
    )
    .await;
    assert_eq!(late_stdin.error_code, Some(code::SESSION_NOT_FOUND));
    assert!(
        late_stdin.text.contains("already exited"),
        "{}",
        late_stdin.text
    );
    let late_kill = call(
        tools,
        "manage_process",
        json!({"action": "kill", "process_id": 1}),
    )
    .await;
    assert_eq!(late_kill.error_code, Some(code::SESSION_NOT_FOUND));
    assert!(
        late_kill.text.contains("already exited"),
        "{}",
        late_kill.text
    );
}

/// On a pseudo-terminal when requested, pipes otherwise; `cwd` is confined under root.
#[cfg(unix)]
#[tokio::test]
async fn run_command_supports_tty_and_confines_cwd() {
    let (directory, env) = local();
    std::fs::create_dir(directory.path().join("sub")).expect("made");
    let sessions = Sessions::default();
    let tools = tools(&env, &sessions, None);
    let probe = "if test -t 0; then printf terminal; else printf pipes; fi";

    let on_terminal = call(
        &tools,
        "run_command",
        json!({"command_line": probe, "tty": true}),
    )
    .await;
    let on_pipes = call(&tools, "run_command", json!({"command_line": probe})).await;
    let inside = call(
        &tools,
        "run_command",
        json!({"command_line": "pwd", "cwd": "sub"}),
    )
    .await;
    let outside = call(
        &tools,
        "run_command",
        json!({"command_line": "pwd", "cwd": "../"}),
    )
    .await;

    assert!(
        on_terminal.text.starts_with("terminal"),
        "{}",
        on_terminal.text
    );
    assert_eq!(on_pipes.text, "pipes");
    assert_eq!(inside.text.trim(), format!("{}/sub", env.root()));
    assert_eq!(outside.error_code, Some(code::PATH_NOT_ALLOWED));
    assert!(sessions.is_quiescent());
}
