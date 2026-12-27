//! A run's end closes every background session its calls left open, daemons
//! allow mid-run boundary checkpoints, and resuming after stop/migration
//! injects `daemon_stopped_on_migrate`.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ResultOutcome;
use af_core::test_util::trace::Capture;
use af_egress::testing::{CountingMint, RecordingTransport};
use af_wire::activity::ActivityFrame;
use af_wire::run::{RunPayload, TurnWorkspace};
use af_wire::tool_trace::ToolCallStatus;
use afr_guest_client::ProcessId;
use afr_telemetry::labels::BackgroundProcessExitKind;
use afr_telemetry::testing::{Recorded, Tally, scoped};
use afr_tools::Catalog;
use afr_tools::catalog::RUN_COMMAND;
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use guffbolt::Chunk;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::Loop;
use super::finish::{DETAIL_STOPPED, EVENT_SESSIONS_INTERRUPTED};
use super::tests::completions;
use crate::engine::{AgentEngine, AgentRun, Meter, RunOutput};
use crate::fixture::{Frames, Script, call, payload, say, unbounded};
use crate::testing::Discard;
use crate::{
    CommittedRecovery, FileRecoveryPermit, RecoveryBoundarySink, RecoveryReceipt, RecoverySave,
    RecoverySkip, RecoverySnapshot, RecoveryState, TurnRecovery,
};

const BRIEF_WAIT_MS: u64 = 50;
const COMMAND_LINE: &str = "command_line";
const WAIT_MS: &str = "wait_ms_before_async";
const SESSIONS_FIELD: &str = "sessions";
const FIRST_CALL: &str = "c1";
const DEV_SERVER: &str = "npm run dev";
const ANSWER: &str = "both are running";

fn opening(id: &str, cmd: &str, wait_ms: Option<u64>, daemon: bool) -> Chunk {
    call(
        id,
        RUN_COMMAND.name(),
        json!({COMMAND_LINE: cmd, WAIT_MS: wait_ms, "daemon": daemon}),
    )
}

pub(super) async fn drive_in(
    script: &Script,
    run: &RunPayload<'_>,
    agent: &ScriptedGuest,
    stop: &CancellationToken,
) -> (RunOutput, Vec<ActivityFrame<'static>>) {
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let frames = Frames::default();
    let sink = frames.sink();
    let run = AgentRun {
        workspace: crate::PreparedWorkspace::default(),
        browser: None,
        recovery: None,
        recovered_durable_task: None,
        recovered_turn: None,
        prepared_durable_task: None,
        run,
        memory: afr_memory::Seed::default(),
        agent: &afr_guest_client::AgentSlot::ready(agent),
        mint: &CountingMint::never(),
        checkpoint: &Discard,
        inbox: &crate::testing::NoInbox,
        events: &sink,
        meter: &Meter::default(),
        verbs: &afr_tools::CLOSED,
        stop,
    };
    let output = engine.run(run).await.unwrap();
    (output, frames.taken())
}

fn session_run() -> RunPayload<'static> {
    payload(&[RUN_COMMAND.name()], unbounded())
}

fn interrupted_any(capture: &Capture) -> bool {
    capture
        .events()
        .iter()
        .any(|event| event.field("event") == Some(EVENT_SESSIONS_INTERRUPTED))
}

#[tokio::test(start_paused = true)]
async fn test_sessions_close_at_run_end() {
    let capture = Capture::install();
    let script = Script::new([
        vec![
            opening(FIRST_CALL, DEV_SERVER, Some(BRIEF_WAIT_MS), true),
            opening("c2", "tail -f build.log", Some(BRIEF_WAIT_MS), true),
        ],
        vec![say(ANSWER)],
    ]);
    let agent = ScriptedGuest::new([
        ScriptedProcess::stays_open("ready\n"),
        ScriptedProcess::stays_open(""),
    ]);

    let (output, frames) =
        drive_in(&script, &session_run(), &agent, &CancellationToken::new()).await;

    assert_eq!(output.result.content, ANSWER);
    assert_eq!(
        completions(&frames),
        [
            ("1".to_owned(), ToolCallStatus::Succeeded),
            ("2".to_owned(), ToolCallStatus::Succeeded),
        ]
    );
    assert_eq!(agent.killed(), [ProcessId::new(1), ProcessId::new(2)]);
    let closed = capture.only(EVENT_SESSIONS_INTERRUPTED);
    assert_eq!(closed.level, tracing::Level::INFO);
    assert_eq!(closed.field(SESSIONS_FIELD), Some("2"));
    assert_eq!(closed.field("run_id"), Some("run-1"));
}

#[tokio::test(start_paused = true)]
async fn a_session_whose_call_the_run_stopped_is_still_closed() {
    let capture = Capture::install();
    let script = Script::new([vec![opening(FIRST_CALL, DEV_SERVER, None, false)]]);
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let stop = CancellationToken::new();
    let stopping = stop.clone();
    let stopper = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(BRIEF_WAIT_MS)).await;
        stopping.cancel();
    });

    let (output, frames) = drive_in(&script, &session_run(), &agent, &stop).await;
    stopper.await.unwrap();

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a stopped run is not a completed one");
    };
    assert_eq!(failure.detail, DETAIL_STOPPED);
    assert_eq!(
        completions(&frames),
        [("1".to_owned(), ToolCallStatus::Interrupted)]
    );
    assert_eq!(agent.killed(), [ProcessId::new(1)], "registered, so killed");
    assert_eq!(
        capture
            .only(EVENT_SESSIONS_INTERRUPTED)
            .field(SESSIONS_FIELD),
        Some("1")
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_whose_sessions_all_ended_kills_nothing() {
    let capture = Capture::install();
    let script = Script::new([
        vec![opening(FIRST_CALL, "make", Some(BRIEF_WAIT_MS), false)],
        vec![say("built")],
    ]);
    let agent = ScriptedGuest::new([ScriptedProcess::exits("ok\n", 0)]);

    let (_output, frames) =
        drive_in(&script, &session_run(), &agent, &CancellationToken::new()).await;

    assert_eq!(
        completions(&frames),
        [("1".to_owned(), ToolCallStatus::Succeeded)]
    );
    assert_eq!(agent.killed(), [] as [ProcessId; 0]);
    assert!(!interrupted_any(&capture));
}

#[derive(Debug, Default)]
struct CaptureSink {
    saved: Mutex<Vec<TurnRecovery>>,
}

#[async_trait::async_trait]
impl RecoveryBoundarySink for CaptureSink {
    fn workspace(&self) -> Result<TurnWorkspace, RecoverySkip> {
        Ok(TurnWorkspace::ApiOnly)
    }

    fn try_reserve(&self, _task: bool) -> Result<Option<FileRecoveryPermit>, RecoverySkip> {
        Ok(None)
    }

    async fn save(&self, snapshot: RecoverySnapshot) -> crate::Result<RecoverySave> {
        let RecoveryState::Turn(turn) = snapshot.state else {
            return Ok(RecoverySave::Skipped(RecoverySkip::BusyAgent));
        };
        let descriptor = af_wire::run::TurnResume {
            checkpoint_id: af_wire::run::CheckpointOperationId(
                "019f0000-0000-7000-8000-000000000099".to_owned(),
            ),
            generation: 1,
            format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
            scope: turn.scope.clone(),
            manifest_root: af_core::etag::sha256_hex(b"manifest"),
            history_digest: af_core::etag::sha256_hex(&turn.history),
        };
        let recovered = TurnRecovery {
            descriptor: descriptor.clone(),
            workspace: TurnWorkspace::ApiOnly,
            adopted: turn.folds,
            history: turn.history,
        };
        self.saved.lock().unwrap().push(recovered);
        Ok(RecoverySave::Committed(Box::new(RecoveryReceipt {
            run_id: snapshot.run_id,
            turn_id: snapshot.turn_id,
            fencing_token: snapshot.fencing_token,
            checkpoint: CommittedRecovery::Turn(descriptor),
        })))
    }
}

async fn resume_last_user(run: &RunPayload<'_>, saved: &TurnRecovery) -> String {
    let resume_script = Script::new([vec![say("restarted")]]);
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let resume_engine = Loop::new(Catalog::hosted(Arc::new(transport)), resume_script.replay());
    let mut resumed_run = run.clone();
    resumed_run.turn_resume = Some(saved.descriptor.clone());
    let frames = Frames::default();
    let events = frames.sink();
    let resumed_out = resume_engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            recovered_durable_task: None,
            recovered_turn: Some(saved),
            prepared_durable_task: None,
            run: &resumed_run,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::ready(&ScriptedGuest::new([])),
            mint: &CountingMint::never(),
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &events,
            meter: &Meter::default(),
            verbs: &afr_tools::CLOSED,
            stop: &CancellationToken::new(),
        })
        .await
        .unwrap();
    assert_eq!(resumed_out.result.content, "restarted");
    drop(frames.taken());
    let sent_resume = resume_script.sent();
    sent_resume
        .first()
        .unwrap()
        .messages
        .iter()
        .rev()
        .find_map(|msg| match msg {
            guffbolt::Message::User { parts } => parts
                .iter()
                .find_map(guffbolt::Part::as_text)
                .map(str::to_owned),
            _ => None,
        })
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn test_daemon_survives_boundary_checkpoint_and_injects_migrate_notice_on_resume() {
    let id = |n: u32| format!("019f0000-0000-7000-8000-{n:012x}");
    let mut run = payload(&[RUN_COMMAND.name()], unbounded());
    run.event.workspace_id = id(1).into();
    run.event.fleet_id = id(2).into();
    run.event.turn_id = id(3).into();
    run.run_id = id(5).into();

    let (tally, received) = Tally::new();
    let script = Script::new([
        vec![opening(FIRST_CALL, DEV_SERVER, Some(BRIEF_WAIT_MS), true)],
        vec![say("daemon running")],
    ]);
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("listening\n")]);
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(Catalog::hosted(Arc::new(transport)), script.replay());
    let sink = CaptureSink::default();
    let frames = Frames::default();
    let events = frames.sink();

    let output = scoped(tally, async {
        engine
            .run(AgentRun {
                workspace: crate::PreparedWorkspace::default(),
                browser: None,
                recovery: Some(&sink),
                recovered_durable_task: None,
                recovered_turn: None,
                prepared_durable_task: None,
                run: &run,
                memory: afr_memory::Seed::default(),
                agent: &afr_guest_client::AgentSlot::ready(&agent),
                mint: &CountingMint::never(),
                checkpoint: &Discard,
                inbox: &crate::testing::NoInbox,
                events: &events,
                meter: &Meter::default(),
                verbs: &afr_tools::CLOSED,
                stop: &CancellationToken::new(),
            })
            .await
            .unwrap()
    })
    .await;

    assert_eq!(output.result.content, "daemon running");
    drop(frames.taken());
    let saved = sink.saved.lock().unwrap().clone();
    assert_eq!(
        saved.len(),
        1,
        "daemon must not trigger BusySessions at boundary checkpoint"
    );
    let recorded: Vec<Recorded> = received.try_iter().collect();
    assert!(
        recorded.contains(&Recorded::BackgroundProcess(
            true,
            BackgroundProcessExitKind::Migrated
        )),
        "turn-end daemon stop records migrated metric: {recorded:?}"
    );

    let last_user = resume_last_user(&run, saved.first().unwrap()).await;
    assert!(
        last_user.contains("[daemon_stopped_on_migrate]"),
        "expected daemon_stopped_on_migrate notice: {last_user}"
    );
    assert!(
        last_user.contains(DEV_SERVER),
        "notice names stopped daemon command: {last_user}"
    );
}
