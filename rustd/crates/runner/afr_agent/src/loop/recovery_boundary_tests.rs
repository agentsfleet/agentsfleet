//! An ordinary root saves its checkpoint at the boundary before each model
//! call after the first: a skip or a refused reservation leaves the run
//! answering, and a receipt for another attempt or a failed cleanup stops it.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicUsize, Ordering};

use af_wire::run::{RunPayload, TurnWorkspace};
use afr_tools::CatalogTool;
use afr_tools::catalog::{MESSAGE, UPDATE_PLAN};
use tokio_util::sync::CancellationToken;

use super::quiet_tests::Asks;
use super::tests::engine;
use crate::engine::{AgentEngine as _, AgentRun, Meter, RunOutput};
use crate::fixture::{Canned, Frames, Script, call, payload, say, unbounded};
use crate::testing::Discard;
use crate::{
    CommittedRecovery, FileRecoveryPermit, Publication, RecoveryBoundarySink, RecoveryReceipt,
    RecoverySave, RecoverySkip, RecoverySnapshot, ResultOutcome,
};

/// What the scripted capture owner answers a save with.
#[derive(Debug, Clone, Copy)]
pub(super) enum Answer {
    /// No new generation: the guest agent was busy.
    Skipped,
    /// A committed receipt for another attempt.
    Elsewhere,
    /// Cleanup failed after the capture.
    Failed,
    /// The save resumed the run; its publication's owner went without a word.
    Lost,
    /// Skipped at the first save, cleanup failed at every later one.
    SkippedThenFailed,
}

/// A capture owner whose workspace is ready, whose reservation refuses with
/// `refusal` when set, and whose saves answer `answer`.
#[derive(Debug)]
pub(super) struct Sink {
    refusal: Option<RecoverySkip>,
    answer: Answer,
    pub(super) saves: AtomicUsize,
    stop: CancellationToken,
}

impl Sink {
    pub(super) fn new(refusal: Option<RecoverySkip>, answer: Answer) -> Self {
        Self {
            refusal,
            answer,
            saves: AtomicUsize::new(0),
            stop: CancellationToken::new(),
        }
    }
}

#[async_trait::async_trait]
impl RecoveryBoundarySink for Sink {
    fn workspace(&self) -> Result<TurnWorkspace, RecoverySkip> {
        Ok(TurnWorkspace::ApiOnly)
    }

    fn try_reserve(&self, _task: bool) -> Result<Option<FileRecoveryPermit>, RecoverySkip> {
        self.refusal.map_or(Ok(None), Err)
    }

    async fn save(&self, snapshot: RecoverySnapshot) -> crate::Result<RecoverySave> {
        let earlier = self.saves.fetch_add(1, Ordering::SeqCst);
        match self.answer {
            Answer::SkippedThenFailed if earlier == 0 => {
                Ok(RecoverySave::Skipped(RecoverySkip::BusyAgent))
            }
            Answer::Skipped => Ok(RecoverySave::Skipped(RecoverySkip::BusyAgent)),
            Answer::Elsewhere => Ok(RecoverySave::Committed(Box::new(RecoveryReceipt {
                run_id: "019f0000-0000-7000-8000-0000000000ff".to_owned(),
                turn_id: snapshot.turn_id,
                fencing_token: snapshot.fencing_token,
                checkpoint: CommittedRecovery::DurableTask {
                    checkpoint_id: "019f0000-0000-7000-8000-0000000000fe".to_owned(),
                    generation: 1,
                    history_digest: "0".repeat(64),
                },
            }))),
            Answer::Failed | Answer::SkippedThenFailed => {
                self.stop.cancel();
                Err(crate::error::recovery_invalid("the workspace did not thaw"))
            }
            Answer::Lost => {
                let (_owner, publication) = Publication::channel();
                Ok(RecoverySave::Publishing(publication))
            }
        }
    }
}

/// An ordinary run that may be recovered: its identities are the ones a
/// checkpoint scope carries.
pub(super) fn recoverable() -> RunPayload<'static> {
    let id = |number: u32| format!("019f0000-0000-7000-8000-{number:012x}");
    let mut run = payload(&[UPDATE_PLAN.name(), MESSAGE.name()], unbounded());
    run.event.workspace_id = id(1).into();
    run.event.fleet_id = id(2).into();
    run.event.turn_id = id(3).into();
    run.run_id = id(5).into();
    run
}

/// `run` driven to its end over a call and an answer, saving through `sink`.
async fn drive(run: &RunPayload<'_>, sink: &Sink) -> RunOutput {
    let script = Script::new([
        vec![call("c1", UPDATE_PLAN.name(), serde_json::json!({}))],
        vec![say("done")],
    ]);
    drive_over(
        run,
        sink,
        &script,
        vec![Canned::boxed(&UPDATE_PLAN, "planned")],
    )
    .await
}

/// `run` driven over `script` with `tools`, saving through `sink`.
async fn drive_over(
    run: &RunPayload<'_>,
    sink: &Sink,
    script: &Script,
    tools: Vec<Box<CatalogTool>>,
) -> RunOutput {
    let engine = engine(tools, script);
    let frames = Frames::default();
    let events = frames.sink();
    let stop = sink.stop.clone();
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
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &events,
            meter: &Meter::default(),
            stop: &stop,
        })
        .await;
    drop(frames.taken());
    output.unwrap()
}

#[tokio::test]
async fn a_skipped_or_unreserved_boundary_leaves_the_run_answering() {
    for (sink, saves) in [
        (Sink::new(None, Answer::Skipped), 1),
        (
            Sink::new(Some(RecoverySkip::BusyStorage), Answer::Skipped),
            0,
        ),
    ] {
        let output = drive(&recoverable(), &sink).await;

        assert_eq!(output.result.content, "done");
        assert_eq!(sink.saves.load(Ordering::SeqCst), saves);
    }
}

#[tokio::test]
async fn a_root_that_cannot_be_captured_skips_its_checkpoint_and_answers() {
    let mut run = recoverable();
    // A scope that names no fleet identifier is one no checkpoint can carry.
    run.event.fleet_id = "fleet-1".into();
    let sink = Sink::new(None, Answer::Skipped);

    let output = drive(&run, &sink).await;

    assert_eq!(output.result.content, "done");
    assert_eq!(sink.saves.load(Ordering::SeqCst), 0, "nothing was captured");
}

#[tokio::test]
async fn a_receipt_for_another_attempt_or_a_failed_cleanup_stops_the_run() {
    for answer in [Answer::Elsewhere, Answer::Failed] {
        let sink = Sink::new(None, answer);

        let output = drive(&recoverable(), &sink).await;

        let ResultOutcome::Failed(failure) = output.result.outcome else {
            panic!("{answer:?} ended {:?}", output.result.outcome);
        };
        assert_eq!(
            failure.detail,
            "the run's saved progress could not be confirmed"
        );
        assert_eq!(sink.saves.load(Ordering::SeqCst), 1, "{answer:?}");
        assert!(output.result.content.is_empty(), "{answer:?}");
    }
}

/// A publication whose owner went before it said how it ended stops the run
/// at its end: no save is waited for forever and none is trusted.
#[tokio::test]
async fn a_publication_lost_at_the_runs_end_stops_the_run() {
    let sink = Sink::new(None, Answer::Lost);

    let output = drive(&recoverable(), &sink).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a lost publication ended {:?}", output.result.outcome);
    };
    assert_eq!(
        failure.detail,
        "the run's saved progress could not be confirmed"
    );
    assert_eq!(sink.saves.load(Ordering::SeqCst), 1);
    assert!(output.result.content.is_empty());
}

/// The next boundary finds the publication lost and stops the run before its
/// next model call is sent.
#[tokio::test]
async fn a_publication_lost_before_the_next_boundary_stops_the_run_there() {
    let script = Script::new([
        vec![call("c1", UPDATE_PLAN.name(), serde_json::json!({}))],
        vec![call("c2", UPDATE_PLAN.name(), serde_json::json!({}))],
        vec![say("done")],
    ]);
    let sink = Sink::new(None, Answer::Lost);

    let output = drive_over(
        &recoverable(),
        &sink,
        &script,
        vec![Canned::boxed(&UPDATE_PLAN, "planned")],
    )
    .await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a lost publication ended {:?}", output.result.outcome);
    };
    assert_eq!(
        failure.detail,
        "the run's saved progress could not be confirmed"
    );
    assert_eq!(sink.saves.load(Ordering::SeqCst), 1, "no second save");
    assert_eq!(script.sent().len(), 2, "the third request was never sent");
}

/// A run that ends asking the person saves its checkpoint at the question; a
/// save the owner refused or lost is already logged, and the run still
/// reports the question.
#[tokio::test]
async fn a_run_that_asks_the_person_saves_at_the_question_and_still_reports_it() {
    for answer in [Answer::Skipped, Answer::SkippedThenFailed] {
        let script = Script::new([
            vec![call("c1", UPDATE_PLAN.name(), serde_json::json!({}))],
            vec![call("c2", MESSAGE.name(), serde_json::json!({}))],
        ]);
        let sink = Sink::new(None, answer);

        let output = drive_over(
            &recoverable(),
            &sink,
            &script,
            vec![
                Canned::boxed(&UPDATE_PLAN, "planned"),
                Asks::boxed(&MESSAGE),
            ],
        )
        .await;

        assert_eq!(output.result.outcome, ResultOutcome::Waiting, "{answer:?}");
        assert_eq!(output.result.content, "Ship it?", "{answer:?}");
        assert_eq!(
            sink.saves.load(Ordering::SeqCst),
            2,
            "{answer:?}: the boundary before the second call, and the question's"
        );
    }
}

#[tokio::test]
async fn an_assigned_checkpoint_with_no_restored_state_refuses_the_run_before_any_model_call() {
    use af_wire::run::{CheckpointOperationId, TurnResume, TurnScope};

    let id = |number: u32| CheckpointOperationId(format!("019f0000-0000-7000-8000-{number:012x}"));
    let mut run = recoverable();
    run.turn_resume = Some(TurnResume {
        checkpoint_id: id(6),
        generation: 1,
        format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
        scope: TurnScope {
            workspace_id: id(1),
            fleet_id: id(2),
            turn_id: id(3),
            workspace: TurnWorkspace::ApiOnly,
        },
        manifest_root: af_core::etag::sha256_hex(b"manifest"),
        history_digest: af_core::etag::sha256_hex(b"history"),
    });
    let script = Script::new([vec![say("done")]]);
    let engine = engine(vec![], &script);
    let frames = Frames::default();
    let events = frames.sink();
    let stop = CancellationToken::new();

    let refused = engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            recovered_durable_task: None,
            recovered_turn: None,
            prepared_durable_task: None,
            run: &run,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &events,
            meter: &Meter::default(),
            stop: &stop,
        })
        .await
        .err()
        .unwrap();

    assert_eq!(
        refused.code(),
        af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
    );
    assert!(
        refused
            .to_string()
            .contains("assigned recovery has no single complete restore owner"),
        "{refused}"
    );
    assert!(script.sent().is_empty(), "the model was called");
    assert!(frames.taken().is_empty(), "a refused run sends no frame");
}
