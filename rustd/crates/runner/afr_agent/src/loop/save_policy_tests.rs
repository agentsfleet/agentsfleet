//! Which boundaries save at all, how a refusal for missing storage is told,
//! and how long the run is told it waited on its saves.
#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::test_util::trace::Capture;
use af_wire::durable_task::CheckpointSandbox;
use af_wire::run::{RunPayload, TurnWorkspace};
use afr_tools::catalog::{FILE_WRITE, UPDATE_PLAN};
use tokio_util::sync::CancellationToken;

use super::tests::engine;
use crate::engine::{AgentEngine as _, AgentRun, Meter};
use crate::fixture::{Canned, Frames, Script, call, payload, say, unbounded};
use crate::testing::Discard;
use crate::{
    FileRecoveryPermit, RecoveryBoundarySink, RecoverySave, RecoverySkip, RecoverySnapshot,
};

/// A capture owner that counts the saves it is handed, answers each with
/// `answer` after `delay`, and adds up the save time it is told.
#[derive(Debug)]
struct Counting {
    workspace: TurnWorkspace,
    answer: RecoverySkip,
    delay: Duration,
    saves: AtomicUsize,
    optional: Mutex<Vec<bool>>,
    spent: Mutex<Duration>,
}

impl Counting {
    fn new(workspace: TurnWorkspace, answer: RecoverySkip) -> Self {
        Self {
            workspace,
            answer,
            delay: Duration::ZERO,
            saves: AtomicUsize::new(0),
            optional: Mutex::new(Vec::new()),
            spent: Mutex::new(Duration::ZERO),
        }
    }

    fn saves(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl RecoveryBoundarySink for Counting {
    fn workspace(&self) -> Result<TurnWorkspace, RecoverySkip> {
        Ok(self.workspace.clone())
    }

    fn try_reserve(&self, _task: bool) -> Result<Option<FileRecoveryPermit>, RecoverySkip> {
        Ok(None)
    }

    async fn save(&self, snapshot: RecoverySnapshot) -> crate::Result<RecoverySave> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        self.optional.lock().unwrap().push(snapshot.optional);
        tokio::time::sleep(self.delay).await;
        Ok(RecoverySave::Skipped(self.answer))
    }

    fn spent(&self, saving: Duration) {
        *self.spent.lock().unwrap() += saving;
    }
}

/// A workspace taken in a sandbox, as a run with one records it.
fn files() -> TurnWorkspace {
    TurnWorkspace::Files {
        toolbox_digest: "a".repeat(64),
        sandbox: CheckpointSandbox {
            engine: af_wire::runner::SandboxEngine::Firecracker,
            guest_agent_digest: None,
        },
    }
}

/// An ordinary run offered `tools` whose identities a checkpoint scope carries.
fn recoverable(tools: &[&str], resume: bool) -> RunPayload<'static> {
    let id = |number: u32| format!("019f0000-0000-7000-8000-{number:012x}");
    let mut run = payload(tools, unbounded());
    run.event.workspace_id = id(1).into();
    run.event.fleet_id = id(2).into();
    run.event.turn_id = id(3).into();
    run.run_id = id(5).into();
    run.resume_from_checkpoint = resume;
    run
}

/// Runs `run` to its end over `sink`, the model calling `tool` twice before
/// it answers.
async fn ran(run: &RunPayload<'_>, sink: &Counting, tool: &'static afr_tools::Entry) -> String {
    let script = Script::new([
        vec![call("c1", tool.name(), serde_json::json!({}))],
        vec![call("c2", tool.name(), serde_json::json!({}))],
        vec![say("done")],
    ]);
    let engine = engine(
        vec![Canned::boxed(tool, "first"), Canned::boxed(tool, "second")],
        &script,
    );
    let (frames, stop) = (Frames::default(), CancellationToken::new());
    let events = frames.sink();
    let agent = afr_guest_client::AgentSlot::unavailable(afr_guest_client::Unavailable::NoSandbox);
    let mint = af_egress::testing::CountingMint::never();
    let meter = Meter::default();
    let output = engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: Some(sink),
            recovered_durable_task: None,
            recovered_turn: None,
            prepared_durable_task: None,
            run,
            memory: afr_memory::Seed::default(),
            agent: &agent,
            mint: &mint,
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &events,
            meter: &meter,
            stop: &stop,
        })
        .await
        .unwrap();
    drop(frames.taken());
    output.result.content.into_owned()
}

// Value: protects=no save is taken that nothing could read or that holds
// nothing new; fails_when=resume off still saves, or a workspace no sandbox
// call touched is frozen and saved; why_new=every run with a sandbox saved
// before each model call; seam=the agent loop over a counting capture owner.
#[tokio::test]
async fn a_turn_with_resume_off_makes_no_checkpoint_call() {
    let resume_off = Counting::new(TurnWorkspace::ApiOnly, RecoverySkip::Unavailable);
    let run = recoverable(&[UPDATE_PLAN.name()], false);
    assert_eq!(ran(&run, &resume_off, &UPDATE_PLAN).await, "done");
    assert_eq!(
        resume_off.saves(),
        0,
        "nothing reads a save resume cannot use"
    );

    let unchanged = Counting::new(files(), RecoverySkip::Unavailable);
    let run = recoverable(&[UPDATE_PLAN.name()], true);
    ran(&run, &unchanged, &UPDATE_PLAN).await;
    assert_eq!(
        unchanged.saves(),
        0,
        "no call could have changed the workspace"
    );

    let changed = Counting::new(files(), RecoverySkip::Unavailable);
    let run = recoverable(&[FILE_WRITE.name()], true);
    ran(&run, &changed, &FILE_WRITE).await;
    assert_eq!(
        changed.saves(),
        2,
        "a sandbox call makes each later boundary save"
    );
    assert_eq!(*changed.optional.lock().unwrap(), [true, true]);
}

// Value: protects=missing storage is said once per run at info and asked no
// more; fails_when=each boundary asks again or logs at debug; why_new=the
// refusal was retried as an outage at every boundary; seam=the agent loop
// over a capture owner answering unconfigured.
#[tokio::test]
async fn a_save_found_unconfigured_is_said_once_and_asked_no_more() {
    let capture = Capture::install();
    let sink = Counting::new(TurnWorkspace::ApiOnly, RecoverySkip::Unconfigured);
    let run = recoverable(&[UPDATE_PLAN.name()], true);
    assert_eq!(ran(&run, &sink, &UPDATE_PLAN).await, "done");

    assert_eq!(sink.saves(), 1, "the second boundary asks nothing");
    // Exactly one, or `only` fails the test naming every event said.
    let said = capture.only("run_checkpoint_unconfigured");
    assert_eq!(said.level, tracing::Level::INFO);
    assert_eq!(
        said.field("error_code"),
        Some(af_core::error_code::RUN_CHECKPOINT_UNCONFIGURED.as_str())
    );
}

// Value: protects=time the run spends on its saves reaches the summary as
// its own figure; fails_when=a save's wait is not told to the capture owner,
// so the summary counts it as the model's; why_new=save time was inside
// model_ms; seam=the agent loop over a capture owner that takes 40 ms a save.
#[tokio::test]
async fn the_run_summary_reports_checkpoint_time_apart_from_model_time() {
    let mut sink = Counting::new(TurnWorkspace::ApiOnly, RecoverySkip::Unavailable);
    sink.delay = Duration::from_millis(40);
    let run = recoverable(&[UPDATE_PLAN.name()], true);
    ran(&run, &sink, &UPDATE_PLAN).await;

    assert_eq!(sink.saves(), 2);
    assert!(
        *sink.spent.lock().unwrap() >= Duration::from_millis(80),
        "each save's wait is told as save time: {:?}",
        sink.spent.lock().unwrap()
    );
}
