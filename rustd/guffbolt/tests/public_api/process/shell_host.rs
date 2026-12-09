//! `run_command` inline execution on this host: clean exits, failing exits,
//! signals, environment variables, and strict argument validation.

use super::*;

#[cfg(unix)]
#[tokio::test]
async fn run_command_reads_clean_exit_and_clean_env() {
    let (_directory, env) = local();
    let sessions = Sessions::default();
    let tools = tools(&env, &sessions, None);

    let output = call(
        &tools,
        "run_command",
        json!({"command_line": "printf '%s|%s|%s|%s' \"$LANG\" \"$TERM\" \"$NO_COLOR\" \"${HOME-unset}\""}),
    )
    .await;

    assert_eq!(output.text, "C.UTF-8|dumb|1|unset");
    assert_eq!((output.exit_code, output.error_code), (Some(0), None));
}

#[cfg(unix)]
#[tokio::test]
async fn run_command_reports_failing_exit_and_signal() {
    let (_directory, env) = local();
    let sessions = Sessions::default();
    let tools = tools(&env, &sessions, None);

    let failed = call(
        &tools,
        "run_command",
        json!({"command_line": "printf out; exit 3"}),
    )
    .await;
    let signaled = call(
        &tools,
        "run_command",
        json!({"command_line": "kill -KILL $$"}),
    )
    .await;

    assert_eq!(failed.text, "out\nProcess exited with code 3");
    assert_eq!((failed.exit_code, failed.error_code), (Some(3), None));
    assert_eq!(signaled.text, "Process killed by signal 9");
    assert_eq!((signaled.exit_code, signaled.error_code), (Some(137), None));
}

#[tokio::test]
async fn run_command_refuses_unknown_or_missing_arguments() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);

    let unknown = call(
        &tools,
        "run_command",
        json!({"command_line": "true", "bogus": 1}),
    )
    .await;
    let missing = call(&tools, "run_command", json!({})).await;

    assert!(
        unknown
            .text
            .starts_with("[invalid_arguments] unknown field `bogus`"),
        "{}",
        unknown.text
    );
    assert_eq!(
        missing.text,
        "[invalid_arguments] missing field `command_line`"
    );
    assert_eq!(lock(&fake.spawned).len(), 0, "nothing ran");
}
