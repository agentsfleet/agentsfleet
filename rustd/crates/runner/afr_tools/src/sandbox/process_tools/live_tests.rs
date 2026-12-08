//! `run_command` and `manage_process` against the real guest agent over Unix socket.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test module: a harness that cannot start should fail the test loudly"
)]

use std::time::Duration;

use afr_guest_client::Client;
use guffbolt::ToolOutput;
use guffbolt::tools::process::ProcessAction;
use guffbolt::tools::process::manage_process::INPUT_REFUSED;
use serde_json::{Value, json};

use crate::SandboxEnv;
use crate::catalog::{MANAGE_PROCESS, RUN_COMMAND};
use crate::run::Run;
use crate::runtime::ToolErrorCode;
use crate::testing::{Live, call_in, hosted, offered};

const PATIENCE: Duration = Duration::from_secs(20);

fn process_id_from(output: &ToolOutput) -> u64 {
    let marker = "process_id ";
    let after = output
        .text
        .split_once(marker)
        .map(|(_, rest)| rest)
        .expect("backgrounded output names process_id");
    after
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .expect("numeric process_id")
}

#[tokio::test]
async fn test_run_command_and_manage_process_over_live_guest_agent() {
    let scratch = tempfile::tempdir().unwrap();
    let socket = scratch.path().join("agent.sock");
    let root = scratch.path().join("workspace");
    std::fs::create_dir(&root).unwrap();
    let server = tokio::spawn({
        let (socket, root) = (socket.clone(), root.clone());
        async move { afg_agent::serve(&socket, &root).await }
    });
    let client = Client::connect_within(&socket, PATIENCE, af_guest_wire::Sizes::DEFAULT)
        .await
        .unwrap();
    let (catalog, _sent) = hosted();
    let names = [RUN_COMMAND.name(), MANAGE_PROCESS.name()];
    let selection = catalog.select(&names).unwrap();
    let (run_cmd, manage) = (
        offered(&selection, &RUN_COMMAND),
        offered(&selection, &MANAGE_PROCESS),
    );
    let run = Run::default();

    let opened = call_in(
        run_cmd,
        &client,
        &run,
        json!({"command_line": "cat", "wait_ms_before_async": 100}),
    )
    .await;
    let id = process_id_from(&opened);

    let listed: Value = serde_json::from_str(
        &call_in(manage, &client, &run, json!({"action": "list"}))
            .await
            .text,
    )
    .unwrap();
    let first = listed
        .get("processes")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .expect("one process listed");
    assert_eq!(first.get("process_id").and_then(Value::as_u64), Some(id));
    assert_eq!(first.get("status").and_then(Value::as_str), Some("running"));

    for line in ["one\n", "two\n"] {
        let sent = call_in(
            manage,
            &client,
            &run,
            json!({"action": ProcessAction::SendInput, "process_id": id, "input": line}),
        )
        .await;
        assert_eq!(sent.error_code, None, "{}", sent.text);
    }

    tokio::time::sleep(Duration::from_millis(120)).await;
    let status: Value = serde_json::from_str(
        &call_in(
            manage,
            &client,
            &run,
            json!({"action": "status", "process_id": id}),
        )
        .await
        .text,
    )
    .unwrap();
    let tail = status
        .get("output_tail")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(tail.contains("one\n") && tail.contains("two\n"), "{tail}");

    let killed = call_in(
        manage,
        &client,
        &run,
        json!({"action": "kill", "process_id": id}),
    )
    .await;
    assert_eq!(killed.error_code, None, "{}", killed.text);
    assert_eq!(run.sessions.close_all(&SandboxEnv::new(&client)).await, 0);

    drop(client);
    tokio::time::timeout(PATIENCE, server)
        .await
        .expect("guest agent stops once client hangs up")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_missing_or_escaping_cwd_reads_as_the_callers_mistake() {
    let live = Live::start().await;
    std::os::unix::fs::symlink(live.outside(), live.root.join("out")).unwrap();
    let (catalog, _sent) = hosted();
    let selection = catalog.select(&[RUN_COMMAND.name()]).unwrap();
    let run_cmd = offered(&selection, &RUN_COMMAND);
    let run = Run::default();

    let missing = call_in(
        run_cmd,
        &live.client,
        &run,
        json!({"command_line": "true", "cwd": "gone"}),
    )
    .await;
    let escaping = call_in(
        run_cmd,
        &live.client,
        &run,
        json!({"command_line": "true", "cwd": "out"}),
    )
    .await;

    assert_eq!(missing.error_code, Some(ToolErrorCode::FileNotFound.into()));
    assert_eq!(
        escaping.error_code,
        Some(ToolErrorCode::PathNotAllowed.into())
    );
    live.stop().await;
}

#[tokio::test]
async fn test_a_background_process_tail_stays_bounded_past_half_mebibyte() {
    let live = Live::start().await;
    let (catalog, _sent) = hosted();
    let selection = catalog
        .select(&[RUN_COMMAND.name(), MANAGE_PROCESS.name()])
        .unwrap();
    let (run_cmd, manage) = (
        offered(&selection, &RUN_COMMAND),
        offered(&selection, &MANAGE_PROCESS),
    );
    let run = Run::default();
    let cmd = "yes | head -c 700000; read word; echo said-$word; sleep 30";

    let opened = call_in(
        run_cmd,
        &live.client,
        &run,
        json!({"command_line": cmd, "wait_ms_before_async": 400}),
    )
    .await;
    let id = process_id_from(&opened);
    let sent = call_in(
        manage,
        &live.client,
        &run,
        json!({"action": ProcessAction::SendInput, "process_id": id, "input": "go\n"}),
    )
    .await;
    assert_eq!(sent.error_code, None, "{}", sent.text);

    tokio::time::sleep(Duration::from_millis(250)).await;
    let status: Value = serde_json::from_str(
        &call_in(
            manage,
            &live.client,
            &run,
            json!({"action": "status", "process_id": id}),
        )
        .await
        .text,
    )
    .unwrap();
    let tail = status
        .get("output_tail")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(tail.contains("said-go"), "{tail}");
    assert_eq!(
        run.sessions.close_all(&SandboxEnv::new(&live.client)).await,
        1
    );
    live.stop().await;
}

#[tokio::test]
async fn test_send_input_to_closed_stdin_reports_refusal_and_keeps_running() {
    let live = Live::start().await;
    let (catalog, _sent) = hosted();
    let selection = catalog
        .select(&[RUN_COMMAND.name(), MANAGE_PROCESS.name()])
        .unwrap();
    let (run_cmd, manage) = (
        offered(&selection, &RUN_COMMAND),
        offered(&selection, &MANAGE_PROCESS),
    );
    let run = Run::default();
    let opened = call_in(
        run_cmd,
        &live.client,
        &run,
        json!({"command_line": "exec 0<&-; sleep 30", "wait_ms_before_async": 150}),
    )
    .await;
    let id = process_id_from(&opened);

    let mut refused = None;
    for _ in 0..50 {
        let out = call_in(
            manage,
            &live.client,
            &run,
            json!({"action": ProcessAction::SendInput, "process_id": id, "input": "x\n"}),
        )
        .await;
        if out.text.contains(INPUT_REFUSED) {
            refused = Some(out);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let output = refused.expect("closed stdin refuses writes");
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::SandboxUnavailable.into())
    );
    assert_eq!(
        run.sessions.close_all(&SandboxEnv::new(&live.client)).await,
        1
    );
    live.stop().await;
}
