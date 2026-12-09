//! `run_command` on the fake: refused spawn, OOM, vanish, and abandoned output.

use super::*;

#[tokio::test]
async fn run_command_on_an_env_that_refuses_spawn_reads_the_refusal() {
    let cases = [
        (
            EnvErrorKind::Unavailable,
            "[sandbox_unavailable] the guest agent is gone",
        ),
        (
            EnvErrorKind::PathRefused,
            "[path_not_allowed] the guest agent is gone",
        ),
        (
            EnvErrorKind::NotFound,
            "[file_not_found] the guest agent is gone",
        ),
        (
            EnvErrorKind::UnknownProcess,
            "[sandbox_unavailable] the guest agent is gone",
        ),
    ];
    for (kind, expected) in cases {
        let fake = Fake {
            refuse_spawn: Some(EnvError::new(kind, "the guest agent is gone")),
            ..Fake::default()
        };
        let sessions = Sessions::default();
        let tools = tools(&fake, &sessions, None);
        let output = call(&tools, "run_command", json!({"command_line": "true"})).await;
        assert_eq!((output.text.as_str(), output.exit_code), (expected, None));
    }
}

#[tokio::test]
async fn run_command_reads_vanished_and_abandoned_inline_exits() {
    let fake = Fake::acting([
        Act::Vanish,
        Act::End {
            said: "tail",
            ending: Ending::Exited(0),
            abandoned: true,
        },
    ]);
    let sessions = Sessions::default();
    let tools = tools(&fake, &sessions, None);

    let vanished = call(&tools, "run_command", json!({"command_line": "gone"})).await;
    let abandoned = call(&tools, "run_command", json!({"command_line": "bg"})).await;

    assert_eq!(vanished.text, INTERRUPTED);
    assert_eq!(vanished.error_code, Some(guffbolt::ErrorCode::INTERRUPTED));
    assert_eq!(abandoned.text, format!("tail\n{ABANDONED}"));
    assert_eq!(abandoned.exit_code, Some(0));
}
