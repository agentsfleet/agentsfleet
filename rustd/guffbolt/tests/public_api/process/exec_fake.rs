//! `run_command` and `manage_process` on the fake environment with paused clock.

use super::*;
use crate::logged::Logged;
use guffbolt::tools::Limits;
use tracing::instrument::WithSubscriber as _;

/// The sentences a client matches to show a command as still running. The
/// app's tests read this file too, so new wording fails a test on each side.
const LEFT_RUNNING: &str = include_str!("../../fixtures/left_running.json");

#[tokio::test(start_paused = true)]
async fn a_command_left_running_answers_in_the_words_a_client_matches() {
    let sentences: BTreeMap<String, String> =
        serde_json::from_str(LEFT_RUNNING).expect("sentences by kind");
    assert_eq!(sentences.len(), 2, "one for a command, one for a daemon");
    for (kind, sentence) in sentences {
        let fake = Fake::default();
        let sessions = Sessions::default();
        let tools = tools(&fake, &sessions, None);
        let daemon = kind == "daemon";
        let arguments =
            json!({"command_line": "job", "wait_ms_before_async": 50, "daemon": daemon});

        let answered = call(&tools, "run_command", arguments).await;

        assert_eq!(answered.text, sentence.replace("{id}", "1"), "{kind}");
        assert_eq!(answered.exit_code, None, "{kind}");
    }
}

#[tokio::test(start_paused = true)]
async fn manage_process_send_input_refuses_exited_and_reports_write_errors() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);

    let opened = call(
        &tools,
        "run_command",
        json!({"command_line": "job", "wait_ms_before_async": 50}),
    )
    .await;
    assert!(opened.text.contains("process_id 1"), "{}", opened.text);

    fake.say(1, "bye");
    fake.end(1, Ending::Exited(4));
    tokio::task::yield_now().await;
    let _ev = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .expect("exited event");

    let late = call(
        &tools,
        "manage_process",
        json!({"action": "send_input", "process_id": 1, "input": "late"}),
    )
    .await;
    assert_eq!(late.error_code, Some(code::SESSION_NOT_FOUND));
    assert_eq!(lock(&fake.written).len(), 0, "the write was never sent");
    assert!(sessions.is_quiescent());
}

#[tokio::test(start_paused = true)]
async fn manage_process_reports_each_write_refusal_kind() {
    let cases = [
        (EnvErrorKind::UnknownProcess, code::SESSION_NOT_FOUND),
        (EnvErrorKind::InputRefused, code::SANDBOX_UNAVAILABLE),
        (EnvErrorKind::Unavailable, code::SANDBOX_UNAVAILABLE),
    ];
    for (kind, expected_code) in cases {
        let fake = Fake {
            refuse_write: Some(kind),
            ..Fake::default()
        };
        let sessions = Sessions::default();
        let tools = tools(&fake, &sessions, None);
        let _opened = call(
            &tools,
            "run_command",
            json!({"command_line": "job", "wait_ms_before_async": 50}),
        )
        .await;
        let output = call(
            &tools,
            "manage_process",
            json!({"action": "send_input", "process_id": 1, "input": "x"}),
        )
        .await;
        assert_eq!(output.error_code, Some(expected_code), "{}", output.text);
        assert_eq!(lock(&fake.written).len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn run_command_clamps_wait_ms_before_async_to_max_yield() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);

    let started = tokio::time::Instant::now();
    let _short = call(
        &tools,
        "run_command",
        json!({"command_line": "a", "wait_ms_before_async": 25}),
    )
    .await;
    let short_elapsed = started.elapsed();

    let started = tokio::time::Instant::now();
    let _default = call(&tools, "run_command", json!({"command_line": "b"})).await;
    let default_elapsed = started.elapsed();

    let started = tokio::time::Instant::now();
    let _clamped = call(
        &tools,
        "run_command",
        json!({"command_line": "c", "wait_ms_before_async": 99_999}),
    )
    .await;
    let clamped_elapsed = started.elapsed();

    assert_eq!(
        [short_elapsed, default_elapsed, clamped_elapsed],
        [
            Duration::from_millis(25),
            Duration::from_secs(5),
            Limits::DEFAULT.max_yield,
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn run_command_reports_oom_and_frees_slot_on_refused_spawn() {
    let fake = Fake::acting([Act::End {
        said: "half",
        ending: Ending::OutOfMemory,
        abandoned: false,
    }]);
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);

    let output = call(
        &tools,
        "run_command",
        json!({"command_line": "big", "tty": true, "daemon": true}),
    )
    .await;
    assert_eq!(output.text, "half\nProcess killed: out of memory");
    assert_eq!(
        (output.exit_code, output.error_code),
        (Some(137), Some(code::OUT_OF_MEMORY))
    );
    assert!(sessions.is_quiescent());
    let first = lock(&fake.spawned).first().cloned().expect("spawned");
    assert!(first.on_terminal());
    assert!(first.is_daemon());

    let refused_fake = Fake {
        refuse_spawn: Some(EnvError::new(EnvErrorKind::Unavailable, "no room")),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    let refused_tools = super::tools(&refused_fake, &sessions, None);
    let out = call(&refused_tools, "run_command", json!({"command_line": "x"})).await;
    assert_eq!(out.text, "[sandbox_unavailable] no room");
    assert!(sessions.is_quiescent());
}

/// A call waiting for its command hears the command's end itself, so the run
/// has nothing to wait for beside it.
#[tokio::test(start_paused = true)]
async fn a_command_in_its_inline_wait_is_no_background_work() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    let arguments = json!({"command_line": "job", "wait_ms_before_async": 5000});
    let mut waiting = Box::pin(call(&tools, "run_command", arguments));

    let _started = futures_util::poll!(waiting.as_mut());
    let during = sessions.has_pending_work();
    fake.end(1, Ending::Exited(0));
    let output = waiting.await;

    assert!(!during, "the call waits, not the run");
    assert_eq!(output.exit_code, Some(0));
    assert!(!sessions.has_pending_work());
}

/// A stop drops the call where it waits, and the command runs on. It joins the
/// background, so the run hears its end and never waits on one nobody watches.
#[tokio::test(start_paused = true)]
async fn a_command_whose_call_is_dropped_is_heard_to_its_end() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    let arguments = json!({"command_line": "job", "wait_ms_before_async": 5000});
    let mut waiting = Box::pin(call(&tools, "run_command", arguments));

    let _started = futures_util::poll!(waiting.as_mut());
    fake.say(1, "half");
    drop(waiting);
    let running = sessions.has_pending_work();
    fake.end(1, Ending::Exited(3));
    let event = tokio::time::timeout(Duration::from_secs(5), sessions.next_event()).await;

    assert!(running, "it runs on in the background");
    let ended = event.expect("its end is told");
    assert!(
        matches!(&ended, guffbolt::tools::process::ProcessEvent::Exited { exit_code: Some(3), output_tail, .. } if output_tail == "half"),
        "{ended:?}"
    );
    assert!(sessions.is_quiescent());
}

#[tokio::test(start_paused = true)]
async fn daemon_uses_short_wait_only_when_omitted() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    for (args, ms) in [
        (json!({"command_line":"serve","daemon":true}), 100),
        (
            json!({"command_line":"serve","daemon":true,"wait_ms_before_async":750}),
            750,
        ),
        (
            json!({"command_line":"serve","daemon":true,"wait_ms_before_async":0}),
            0,
        ),
    ] {
        let logs = Logged::default();
        let start = tokio::time::Instant::now();
        let output = call(&tools, "run_command", args)
            .with_subscriber(logs.subscriber())
            .await;
        assert_eq!(start.elapsed(), Duration::from_millis(ms));
        let (_, event) = logs
            .take()
            .into_iter()
            .find(|(_, fields)| {
                fields
                    .get("event")
                    .is_some_and(|name| name == "command_inline_wait_measured")
            })
            .expect("one inline wait");
        let field = |key: &str| event.get(key).map(String::as_str);
        let expected = ms.to_string();
        assert_eq!(field("run_id"), Some("run-1"));
        assert_eq!(
            field("explicit_wait"),
            Some(if ms == 100 { "false" } else { "true" })
        );
        assert_eq!(field("backgrounded"), Some("true"));
        assert_eq!(field("budget_ms"), Some(expected.as_str()));
        assert_eq!(field("wait_ms"), Some(expected.as_str()));
        assert!(!event.values().any(|v| v.contains("serve")));
        assert!(output.text.contains("process_id"), "{}", output.text);
        assert_eq!(output.exit_code, None);
    }
}

#[tokio::test(start_paused = true)]
async fn daemon_reports_early_failure_inline() {
    let fake = Fake::acting([Act::End {
        said: "bind failed",
        ending: Ending::Exited(1),
        abandoned: false,
    }]);
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);
    let args = json!({"command_line":"serve","daemon":true});
    let output = call(&tools, "run_command", args).await;
    assert_eq!(output.exit_code, Some(1));
    assert!(output.text.contains("bind failed"));
    assert!(sessions.is_quiescent());
}
