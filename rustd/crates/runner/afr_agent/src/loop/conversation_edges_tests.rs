//! Edge tests for `Harness`'s `guffbolt::Conversation` background-process
//! callbacks (`StillRunning` filtering, `Exited` drain in `take_input`,
//! `called` process-start emission, `next_runtime_event` empty fast-path, and
//! default `Inbox::wait_ready`).
#![expect(
    clippy::unwrap_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_egress::testing::{CountingMint, RecordingTransport};
use af_guest_wire::Ending;
use af_wire::activity::ActivityFrame;
use afr_guest_client::ProcessId;
use afr_tools::Catalog;
use afr_tools::catalog::RUN_COMMAND;
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use guffbolt::Conversation as _;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{Harness, Loop, Shared, shared};
use crate::engine::{AgentEngine as _, AgentRun, Meter};
use crate::fixture::{Frames, Script, call, payload, say, unbounded};
use crate::testing::Discard;

#[tokio::test(start_paused = true)]
async fn background_still_running_wait_and_exit_drain_in_take_input() {
    let script = Script::new([
        vec![call(
            "c1",
            RUN_COMMAND.name(),
            json!({
                "command_line": "cargo build",
                "wait_ms_before_async": 50,
                "notification_timeout_ms": 100,
                "daemon": false
            }),
        )],
        // No tool calls while non-daemon process 1 is still active -> `called()` emits started,
        // `next_runtime_event()` polls `NoInbox::wait_ready()` (`engine/mod.rs:96,98`) and receives
        // `ProcessEvent::StillRunning` (`conversation.rs:149`).
        vec![say("still building")],
        // Launch a quick daemon while process 1 finishes in the background so the next `take_input`
        // drains `ProcessEvent::Exited` (`conversation.rs:199-201,203`).
        vec![call(
            "c2",
            RUN_COMMAND.name(),
            json!({
                "command_line": "sleep 60",
                "wait_ms_before_async": 50,
                "daemon": true
            }),
        )],
        vec![say("build done")],
    ]);
    let agent = Arc::new(ScriptedGuest::new([
        ScriptedProcess::stays_open("compiling\n"),
        ScriptedProcess::stays_open("ready\n"),
    ]));
    let finisher = Arc::clone(&agent);
    let end_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(170)).await;
        assert!(finisher.end(ProcessId::new(1), Ending::Exited(0)));
    });

    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let run_payload = payload(&[RUN_COMMAND.name()], unbounded());
    let frames = Frames::default();
    let sink = frames.sink();
    let output = engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            recovered_durable_task: None,
            recovered_turn: None,
            prepared_durable_task: None,
            run: &run_payload,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::ready(agent.as_ref()),
            mint: &CountingMint::never(),
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &sink,
            meter: &Meter::default(),
            verbs: &afr_tools::CLOSED,
            stop: &CancellationToken::new(),
        })
        .await
        .unwrap();
    end_task.await.unwrap();

    assert_eq!(output.result.content, "build done");
    let emitted = frames.taken();
    assert!(
        emitted
            .iter()
            .any(|frame| matches!(frame, ActivityFrame::ProcessExited(_))),
        "draining exited process in take_input must emit ProcessExited"
    );
}

#[tokio::test]
async fn next_runtime_event_returns_none_without_active_background_work() {
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let catalog = Catalog::hosted(Arc::new(transport));
    let script = Script::new([vec![say("unused")]]);
    let run_payload = payload(&[RUN_COMMAND.name()], unbounded());
    let provider = af_providers::Connect::connect(&script.replay(), &run_payload).unwrap();
    let selection = catalog.select(&[RUN_COMMAND.name()]).unwrap();
    let scrub = af_secrets::Scrub::new(&run_payload.policy).unwrap();
    let prompt = crate::prompt::Prompt::new(&run_payload, &afr_memory::Seed::default(), true, &[]);
    let agent = ScriptedGuest::new([]);
    let slot = afr_guest_client::AgentSlot::ready(&agent);
    let frames = Frames::default();
    let sink = frames.sink();
    let meter = Meter::default();
    let mint = CountingMint::never();
    let stop = CancellationToken::new();
    let run = AgentRun {
        workspace: crate::PreparedWorkspace::default(),
        browser: None,
        recovery: None,
        recovered_durable_task: None,
        recovered_turn: None,
        prepared_durable_task: None,
        run: &run_payload,
        memory: afr_memory::Seed::default(),
        agent: &slot,
        mint: &mint,
        checkpoint: &Discard,
        inbox: &crate::testing::NoInbox,
        events: &sink,
        meter: &meter,
        verbs: &afr_tools::CLOSED,
        stop: &stop,
    };
    let setup = super::recovery_boundary::prepare_root(
        &run,
        &scrub,
        Vec::new(),
        &prompt.message,
        guffbolt::Inputs::TEXT,
    )
    .unwrap();
    let tools_run = shared::run_state(
        &run,
        setup.memory,
        provider.as_ref(),
        super::RunLimits::default(),
        &afr_tools::HTTP_MCP_TRANSPORT,
        afr_tools::McpDiscoveryCache::new(),
    );
    let backends = afr_tools::Backends::new(&tools_run, run.agent, catalog.transport());
    let backed = backends.tools(&[RUN_COMMAND.name()]).unwrap();
    let shared = Shared::new(
        &run,
        (&selection, backed),
        provider.as_ref(),
        &scrub,
        prompt,
        &tools_run,
    );
    let mut harness = Harness::root(&shared, Vec::new(), None);
    assert!(harness.next_runtime_event().await.is_none());
}
