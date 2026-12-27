//! A resumed task is told which background servers its earlier run left
//! running, since each stopped with that run, and none it had killed itself.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use std::sync::Arc;

use afr_guest_client::{AgentSlot, ProcessId};
use afr_tools::catalog::{ASK_USER, MANAGE_PROCESS, RUN_COMMAND};
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};

use super::recovery::first_messages;
use super::recovery_fixture::receipts;
use super::*;
use crate::{
    DurableTaskRecovery, FileRecoveryPermit, RecoveryBoundarySink, RecoverySave, RecoverySkip,
    RecoverySnapshot, RecoveryState,
};

const SITE: &str = "- process_id 1: npm run dev";
const WORKER: &str = "- process_id 2: npm run worker";
const ASKING: &str = "ask-port";
const ANSWER: &str = "Use port 3000.";

/// A capture owner that keeps every save it is handed.
#[derive(Debug, Default)]
struct Kept(Mutex<Vec<DurableTaskRecovery>>);

#[async_trait::async_trait]
impl RecoveryBoundarySink for Kept {
    fn workspace(&self) -> Result<af_wire::run::TurnWorkspace, RecoverySkip> {
        Err(RecoverySkip::WorkspaceBuilding)
    }

    fn try_reserve(&self, _task: bool) -> Result<Option<FileRecoveryPermit>, RecoverySkip> {
        Ok(None)
    }

    async fn save(&self, snapshot: RecoverySnapshot) -> crate::Result<RecoverySave> {
        let RecoveryState::DurableTask(task) = snapshot.state else {
            return Err(crate::error::recovery_invalid("a task root saved a turn"));
        };
        let mut saves = self.0.lock().expect("fixture mutex is unpoisoned");
        saves.push(task);
        Ok(RecoverySave::Skipped(RecoverySkip::BusyAgent))
    }
}

/// Runs the task's `script` over `agent`'s processes, from `saved` and with
/// the person's answer to its question when there is one.
async fn execute(
    script: &Script,
    agent: &ScriptedGuest,
    sink: &Kept,
    (saved, answer): (Option<&DurableTaskRecovery>, Option<&str>),
) -> crate::Result<crate::RunOutput> {
    let (transport, _sent) = af_egress::testing::RecordingTransport::replying(200, "");
    let catalog = afr_tools::Catalog::hosted(Arc::new(transport));
    let engine = crate::Loop::new(catalog, script.replay());
    let tools = [RUN_COMMAND.name(), MANAGE_PROCESS.name(), ASK_USER.name()];
    let mut this_run = assigned_run(&tools, 16_384);
    if let Some(answer) = answer {
        this_run.event.event_type = af_wire::turn::TurnKind::Continuation;
        this_run.event.request_json =
            serde_json::json!({ "message": answer, "asked_turn_id": SOURCE })
                .to_string()
                .into();
    }
    let native = receipts();
    let prepared = PreparedDurableTask {
        execution_deadline: native.goals.inputs.execution_deadline,
        inputs: native.goals.inputs.clone(),
    };
    engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: Some(sink),
            run: &this_run,
            prepared_durable_task: Some(&prepared),
            recovered_durable_task: saved,
            recovered_turn: None,
            memory: afr_memory::Seed::default(),
            agent: &AgentSlot::ready(agent),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: &native,
            checkpoint: &crate::testing::Discard,
            inbox: &crate::testing::NoInbox,
            events: &|_| {},
            meter: &Meter::default(),
            stop: &tokio_util::sync::CancellationToken::new(),
        })
        .await
}

fn serve(id: &str, command_line: &str) -> guffbolt::Chunk {
    let arguments = serde_json::json!({
        "command_line": command_line,
        "wait_ms_before_async": 50,
        "daemon": true,
    });
    call(id, RUN_COMMAND.name(), arguments)
}

/// The first request of the run that resumes `saved`, and each server that
/// request says was stopped.
async fn resumed(
    saved: &DurableTaskRecovery,
    answer: Option<&str>,
) -> crate::Result<(Vec<guffbolt::Message>, Vec<String>)> {
    let script = Script::new([vec![say("Carrying on."), ended(false)]]);
    let agent = ScriptedGuest::new([]);
    execute(&script, &agent, &Kept::default(), (Some(saved), answer)).await?;
    let messages = first_messages(&script)?;
    let stopped = messages
        .iter()
        .filter_map(|message| match message {
            guffbolt::Message::User { parts } => Some(parts),
            _other => None,
        })
        .flatten()
        .filter_map(guffbolt::Part::as_text)
        .filter_map(|text| text.split_once("[daemon_stopped_on_migrate]"))
        .flat_map(|(_before, notice)| notice.lines().skip(1))
        .map(str::to_owned)
        .collect();
    Ok((messages, stopped))
}

// Value: protects=a resumed task restarts the servers it needs instead of calling dead ones;
// fails_when=a save names no server the run's end stopped, or names one the run had killed;
// seam=the real process tools, each save of one run, and the first resumed provider request.
#[tokio::test(start_paused = true)]
async fn each_save_names_the_servers_that_stopped_with_the_run_and_none_it_killed()
-> crate::Result<()> {
    let kill = serde_json::json!({ "action": "kill", "process_id": 2 });
    let script = Script::new([
        vec![
            serve("site", "npm run dev"),
            serve("worker", "npm run worker"),
            ended(false),
        ],
        vec![call("kill", MANAGE_PROCESS.name(), kill), ended(false)],
        vec![say("The site is up."), ended(false)],
    ]);
    let agent = ScriptedGuest::new([
        ScriptedProcess::stays_open("ready\n"),
        ScriptedProcess::stays_open("ready\n"),
    ]);
    let sink = Kept::default();

    let output = execute(&script, &agent, &sink, (None, None)).await?;

    assert_eq!(
        agent.killed(),
        [ProcessId::new(2), ProcessId::new(1)],
        "the run killed the worker, and its end stopped the site"
    );
    let mut saves = sink.0.into_inner().expect("fixture mutex is unpoisoned");
    saves.push(output.recovery.ok_or_else(crate::decision::unavailable)?);
    let mut told = Vec::new();
    for saved in &saves {
        told.push(resumed(saved, None).await?.1);
    }
    assert_eq!(
        told,
        [vec![SITE, WORKER], vec![SITE], vec![SITE]],
        "with both up, with the worker killed, and at the run's end"
    );
    Ok(())
}

// Value: protects=a task answered after its server stopped learns both, its answer at the asking call;
// fails_when=the save of a waiting run names no server, or the notice parts the call from its result;
// seam=the real ask tool, the waiting run's last saves, and the first resumed provider request.
#[tokio::test(start_paused = true)]
async fn an_answered_task_is_told_its_server_stopped_after_the_answer() -> crate::Result<()> {
    let question = serde_json::json!({ "question": "Which port?" });
    let script = Script::new([
        vec![serve("site", "npm run dev"), ended(false)],
        vec![call(ASKING, ASK_USER.name(), question), ended(false)],
    ]);
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("ready\n")]);
    let sink = Kept::default();

    let output = execute(&script, &agent, &sink, (None, None)).await?;

    assert_eq!(output.result.outcome, crate::ResultOutcome::Waiting);
    assert_eq!(agent.killed(), [ProcessId::new(1)]);
    let mut saves = sink.0.into_inner().expect("fixture mutex is unpoisoned");
    let waiting = saves.pop().ok_or_else(crate::decision::unavailable)?;
    let last = output.recovery.ok_or_else(crate::decision::unavailable)?;
    for saved in [waiting, last] {
        let (messages, stopped) = resumed(&saved, Some(ANSWER)).await?;
        assert_eq!(stopped, [SITE]);
        assert!(
            messages.windows(2).any(|pair| matches!(pair, [
                guffbolt::Message::Assistant { calls, .. },
                guffbolt::Message::ToolResult { call_id, parts },
            ] if calls.iter().any(|call| call.id == ASKING)
                && call_id == ASKING
                && *parts == [guffbolt::Part::text(ANSWER)])),
            "{messages:?}"
        );
    }
    Ok(())
}

// Value: protects=a task whose run was cut short still learns its server stopped;
// fails_when=only a run that ends on an answer or a question saves the servers it stopped;
// seam=a provider reply that never finishes, the run's last save, and the first resumed request.
#[tokio::test(start_paused = true)]
async fn a_run_cut_short_still_names_the_server_that_stopped_with_it() -> crate::Result<()> {
    let script = Script::new([
        vec![serve("site", "npm run dev"), ended(false)],
        vec![say("The site is")],
    ]);
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("ready\n")]);

    let output = execute(&script, &agent, &Kept::default(), (None, None)).await?;

    assert_eq!(
        output.result.outcome,
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the model's reply was cut off before it finished".into(),
        })
    );
    assert_eq!(agent.killed(), [ProcessId::new(1)]);
    let saved = output.recovery.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(resumed(&saved, None).await?.1, [SITE]);
    Ok(())
}

// Value: protects=a key the model put in a server's command never reaches a saved history;
// fails_when=a save keeps a server's command line unmasked, which the restore's own scrub would hide;
// seam=the real process tools and the raw bytes of each save.
#[tokio::test(start_paused = true)]
async fn a_saved_servers_command_line_holds_no_key() -> crate::Result<()> {
    let command_line = format!("KEY={} npm run dev", crate::fixture::API_KEY);
    let script = Script::new([
        vec![serve("site", &command_line), ended(false)],
        vec![say("The site is up."), ended(false)],
    ]);
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("ready\n")]);
    let sink = Kept::default();

    let output = execute(&script, &agent, &sink, (None, None)).await?;

    let mut saves = sink.0.into_inner().expect("fixture mutex is unpoisoned");
    saves.push(output.recovery.ok_or_else(crate::decision::unavailable)?);
    assert_eq!(saves.len(), 2, "one mid-run save, and the run's end");
    for saved in &saves {
        let history = String::from_utf8_lossy(&saved.history);
        assert!(!history.contains(crate::fixture::API_KEY), "{history}");
        let read: serde_json::Value = serde_json::from_slice(&saved.history)?;
        assert_eq!(
            read.pointer("/root/stopped_daemons/0/command_line"),
            Some(&serde_json::json!("KEY=«secret:llm.api_key» npm run dev"))
        );
    }
    Ok(())
}
