//! What a run that ended early says about it: its time, its history, or a stop
//! from outside, each through the root loop and its report's detail.

use std::time::Duration;

use afr_tools::catalog::ASK_USER;
use tokio_util::sync::CancellationToken;

use super::recovery_fixture::*;
use super::*;

const TIME: &str = "the run used all of its time before it finished";
const STOPPED: &str = "the run was stopped before it finished";

/// The failure a run that stopped for `detail` reports.
pub(super) fn failed(detail: &'static str) -> crate::ResultOutcome<'static> {
    crate::ResultOutcome::Failed(crate::Failure {
        class: None,
        detail: detail.into(),
    })
}

/// A task run `left` before its ceiling.
fn with_time(left: Duration) -> Receipts {
    let mut native = receipts();
    native.goals.inputs.execution_deadline =
        Some(af_core::clock::after(af_core::clock::now(), left));
    native
}

/// A saved task that waits on the question it asked.
async fn waiting() -> crate::Result<crate::DurableTaskRecovery> {
    let question = serde_json::json!({ "question": "Which release should I check?" });
    let asked = Script::new([vec![call("ask", ASK_USER.name(), question), ended(false)]]);
    let output = execute_with_tools(&asked, &receipts(), None, &[ASK_USER.name()], None).await?;
    output.recovery.ok_or_else(crate::decision::unavailable)
}

// Value: protects=a run that starts, or resumes a question, with no time left
// says its time ran out; fails_when=a loop that never took a step, or an input
// read cut by the clock, reports a stop nobody made; seam=the native ceiling,
// the root loop's budget and the restored question's own read.
#[tokio::test(start_paused = true)]
async fn a_run_with_no_time_left_says_so() -> crate::Result<()> {
    let spent = with_time(Duration::from_secs(60));
    let script = Script::new([]);
    let fresh = execute(&script, &spent, None).await?;
    assert_eq!(fresh.result.outcome, failed(TIME));
    assert!(script.sent().is_empty(), "no step ran");

    let saved = waiting().await?;
    let tools = [ASK_USER.name()];
    let resumed = execute_with_tools(&script, &spent, Some(&saved), &tools, None).await?;
    assert_eq!(resumed.result.outcome, failed(TIME));

    let mut hung = receipts();
    hung.hangs_from = Some(0);
    let waited = execute_with_tools(&script, &hung, Some(&saved), &tools, None).await?;
    assert_eq!(waited.result.outcome, failed(TIME));
    Ok(())
}

// Value: protects=a person who stops a run is not told the run failed on its
// own; fails_when=the read a stop interrupts names itself as the cause;
// seam=a stop during the task's input read, at a step's start and before a
// restored question.
#[tokio::test(start_paused = true)]
async fn a_read_cut_by_a_stop_names_no_cause_of_its_own() -> crate::Result<()> {
    let saved = waiting().await?;
    for recovered in [None, Some(&saved)] {
        let stop = CancellationToken::new();
        let mut hung = receipts();
        hung.hangs_from = Some(0);
        let (script, tools) = (Script::new([]), [ASK_USER.name()]);
        let running = execute_until(&stop, vec![], &script, &hung, (recovered, &tools, None));
        let stopping = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            stop.cancel();
        };

        let output = tokio::join!(running, stopping).0?;

        assert_eq!(output.result.outcome, failed(STOPPED));
    }
    Ok(())
}

// Value: protects=a task the runner lost sight of says so, wherever in the run
// that happened; fails_when=a failed read lets the run go on, or stops it
// without a reason; seam=the read before a step, after its calls and after the
// answer, each of which reads twice.
#[tokio::test]
async fn a_task_that_cannot_be_read_is_the_reason_the_run_gives() -> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    for (read, steps) in [(0, 0), (2, 1), (4, 1), (6, 2)] {
        let mut native = receipts();
        native.refused_from = Some(read);
        let script = Script::new([
            vec![
                call("plan", tool.name(), serde_json::json!({})),
                ended(false),
            ],
            vec![say("done"), ended(false)],
        ]);
        let never = CancellationToken::new();
        let canned = vec![Canned::boxed(tool, "planned")];
        let run = (None, &[tool.name()][..], None);

        let output = execute_until(&never, canned, &script, &native, run).await?;

        assert_eq!(
            output.result.outcome,
            failed("the task's new input or saved changes could not be read"),
            "read {read}"
        );
        assert_eq!(script.sent().len(), steps, "read {read}");
        assert!(output.task.is_none());
    }
    Ok(())
}

// Value: protects=a person whose task stopped on a silent goal check reads that
// the check did not answer; fails_when=the run's own clock, which ends with the
// time kept for the check, names the run's work instead; seam=a check that
// never answers, at the end of a slice and after an answer.
#[tokio::test(start_paused = true)]
async fn a_goal_check_that_outlasts_the_run_is_the_reason_it_gives() -> crate::Result<()> {
    const LATE: &str =
        "we could not check whether the goal is met, because the check did not answer in time";
    let kept = DECISION_TIME + HANDOFF_TIME;
    for (left, answers) in [(kept, 0), (kept + Duration::from_mins(10), 1)] {
        let mut native = with_time(left);
        native.goals.silent = true;
        let script = Script::new([vec![say("I think it is done."), ended(false)]]);

        let output = execute(&script, &native, None).await?;

        assert_eq!(output.result.outcome, failed(LATE), "{left:?}");
        assert_eq!(script.sent().len(), answers);
        assert!(output.task.is_none());
    }
    Ok(())
}

// Value: protects=a task whose conversation could not be saved says so;
// fails_when=the run answers as finished while its task has no save and no
// report; seam=the root's last save, refused by its own check of the message
// the daemon said the run began with.
#[tokio::test]
async fn a_history_that_cannot_be_saved_is_the_reason_the_run_gives() -> crate::Result<()> {
    let script = Script::new([vec![say("done"), ended(false)]]);
    let mut native = receipts();
    native.task_source = Some(af_wire::run::TaskSource {
        turn_id: SOURCE.to_owned(),
        bytes: af_wire::protocol::MESSAGE_BYTES_MAX + 1,
    });

    let output = execute(&script, &native, None).await?;

    assert_eq!(
        output.result.outcome,
        failed("the task's private history could not be saved")
    );
    assert!(output.task.is_none());
    assert!(output.recovery.is_none());
    assert!(output.result.content.is_empty());
    Ok(())
}

// Value: protects=a person reads the first reason a task stopped, which is the
// one to act on; fails_when=a save lost as the run ends replaces it;
// seam=an empty wallet at the goal check, then the pending save of the last
// boundary.
#[tokio::test]
async fn a_save_lost_after_the_run_stopped_keeps_the_first_reason() -> crate::Result<()> {
    use super::super::super::recovery_boundary_tests::{Answer, Sink, identify};
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let script = Script::new([
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![say("done"), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(vec![Canned::boxed(tool, "planned")], &script);
    let mut this_run = assigned_run(&[tool.name()], 16_384);
    identify(&mut this_run);
    let mut native = receipts();
    native.goals.replies = Mutex::default();
    native.goals.refusal = Some(af_core::error_code::RUN_RENEWAL_NO_CREDITS);
    let prepared = PreparedDurableTask {
        execution_deadline: native.goals.inputs.execution_deadline,
        inputs: native.goals.inputs.clone(),
    };
    let sink = Sink::new(None, Answer::Lost);

    let output = engine
        .run(AgentRun {
            uploads: &[],
            browser: None,
            recovery: Some(&sink),
            run: &this_run,
            prepared_durable_task: Some(&prepared),
            recovered_durable_task: None,
            recovered_turn: None,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: &native,
            checkpoint: &crate::testing::Discard,
            inbox: &crate::testing::NoInbox,
            events: &|_| {},
            meter: &Meter::default(),
            stop: &CancellationToken::new(),
        })
        .await?;

    assert_eq!(sink.saves.load(Ordering::SeqCst), 1, "the save was begun");
    assert_eq!(
        output.result.outcome,
        failed(
            "the task's goal check could not run, because the workspace is out of credit (add credit first)"
        )
    );
    Ok(())
}
