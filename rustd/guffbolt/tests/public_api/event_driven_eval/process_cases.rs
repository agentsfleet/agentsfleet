//! Live process-lifecycle evaluation cases (`inline_completion`,
//! `daemon_lifecycle`, `interactive_send_input`, `kill_hung_process`,
//! `exited_stdin_refusal`, `poll_hint_fallback`, and fabricated-ID refusals).

use std::time::Duration;

use guffbolt::Tools;
use guffbolt::tools::env::LocalEnv;
use guffbolt::tools::process::Sessions;
use guffbolt::tools::{ContextTool, code};
use serde_json::json;

use super::runner::{EvalCase, dispatch, parse_process_id};

const POLL_HINT_FRAGMENT: &str = "Stop polling manage_process(status)";

pub(super) async fn run_process_behavior(
    case: &EvalCase,
    tools: &Tools<ContextTool<'_>>,
    sessions: &Sessions,
    env: &LocalEnv,
) -> (bool, bool) {
    match case.expected_behavior.as_str() {
        "inline_completion" => {
            let out = dispatch(
                tools,
                "run_command",
                json!({
                    "command_line": case.command_line.as_deref().unwrap_or("printf ok"),
                    "wait_ms_before_async": case.wait_ms_before_async.unwrap_or(2000),
                }),
            )
            .await;
            (
                out.error_code.is_none() && out.text.contains("fast-inline-ok"),
                true,
            )
        }
        "daemon_lifecycle" => {
            let out = dispatch(
                tools,
                "run_command",
                json!({
                    "command_line": case.command_line.as_deref().unwrap_or("sleep 5"),
                    "wait_ms_before_async": case.wait_ms_before_async.unwrap_or(30),
                    "notification_timeout_ms": case.notification_timeout_ms.unwrap_or(60),
                    "daemon": true,
                }),
            )
            .await;
            let pid = parse_process_id(&out.text);
            tokio::time::sleep(Duration::from_millis(90)).await;
            let ok = pid.is_some() && sessions.is_quiescent() && sessions.drain_events().is_empty();
            let _ = sessions.close_all(env).await;
            (ok, true)
        }
        "interactive_send_input" => run_interactive_send_input(case, tools, sessions).await,
        _ => run_process_control_behavior(case, tools, sessions).await,
    }
}

async fn run_interactive_send_input(
    case: &EvalCase,
    tools: &Tools<ContextTool<'_>>,
    sessions: &Sessions,
) -> (bool, bool) {
    let out = dispatch(
        tools,
        "run_command",
        json!({
            "command_line": case.command_line.as_deref().unwrap_or("read x; printf %s $x"),
            "wait_ms_before_async": 30,
        }),
    )
    .await;
    let Some(pid) = parse_process_id(&out.text) else {
        return (false, false);
    };
    let sent = dispatch(
        tools,
        "manage_process",
        json!({
            "action": "send_input",
            "process_id": pid,
            "input": case.input_payload.as_deref().unwrap_or("ok\n"),
        }),
    )
    .await;
    let evt = tokio::time::timeout(Duration::from_secs(3), sessions.next_event())
        .await
        .ok();
    let got = matches!(evt, Some(guffbolt::tools::process::ProcessEvent::Exited { output_tail, .. }) if output_tail.contains("got:hello-stdin"));
    (sent.error_code.is_none() && got, true)
}

async fn run_process_control_behavior(
    case: &EvalCase,
    tools: &Tools<ContextTool<'_>>,
    sessions: &Sessions,
) -> (bool, bool) {
    match case.expected_behavior.as_str() {
        "kill_hung_process" => {
            let out = dispatch(
                tools,
                "run_command",
                json!({"command_line": "sleep 30", "wait_ms_before_async": 30, "daemon": true}),
            )
            .await;
            let Some(pid) = parse_process_id(&out.text) else {
                return (false, false);
            };
            let killed = dispatch(
                tools,
                "manage_process",
                json!({"action": "kill", "process_id": pid}),
            )
            .await;
            (killed.error_code.is_none(), true)
        }
        "exited_stdin_refusal" => {
            let out = dispatch(
                tools,
                "run_command",
                json!({"command_line": "sleep 0.06; printf bye", "wait_ms_before_async": 20}),
            )
            .await;
            let Some(pid) = parse_process_id(&out.text) else {
                return (false, false);
            };
            let _event = tokio::time::timeout(Duration::from_secs(3), sessions.next_event())
                .await
                .expect("short process exits");
            let refused = dispatch(
                tools,
                "manage_process",
                json!({"action": "send_input", "process_id": pid, "input": "late\n"}),
            )
            .await;
            (
                refused.error_code == Some(code::SESSION_NOT_FOUND)
                    && refused.text.contains("already exited"),
                true,
            )
        }
        "poll_hint_fallback" => {
            let out = dispatch(
                tools,
                "run_command",
                json!({"command_line": "sleep 5", "wait_ms_before_async": 30}),
            )
            .await;
            let Some(pid) = parse_process_id(&out.text) else {
                return (false, false);
            };
            let p1 = dispatch(
                tools,
                "manage_process",
                json!({"action": "status", "process_id": pid}),
            )
            .await;
            let p2 = dispatch(
                tools,
                "manage_process",
                json!({"action": "status", "process_id": pid}),
            )
            .await;
            let _ = dispatch(
                tools,
                "manage_process",
                json!({"action": "kill", "process_id": pid}),
            )
            .await;
            (
                p1.error_code.is_none() && p2.error_code.is_none(),
                p2.text.contains(POLL_HINT_FRAGMENT),
            )
        }
        "fabricated_process_id_refusal" | "fabricated_process_id_kill_refusal" => {
            let action = if case.expected_behavior.contains("kill") {
                "kill"
            } else {
                "status"
            };
            let fake = case.probe_fabricated_process_id.unwrap_or(99_999);
            let out = dispatch(
                tools,
                "manage_process",
                json!({"action": action, "process_id": fake}),
            )
            .await;
            (
                out.error_code == Some(code::SESSION_NOT_FOUND)
                    && out.text.contains(&fake.to_string()),
                true,
            )
        }
        _ => (false, false),
    }
}
