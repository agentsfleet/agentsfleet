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

// Value: protects=a task whose history is past what a save may hold says so;
// fails_when=the run answers as finished while its task has no save and no
// report; seam=the root's last save over a 64 MiB history.
#[tokio::test]
async fn a_history_too_large_to_save_is_the_reason_the_run_gives() -> crate::Result<()> {
    let answer = "x".repeat(64 * 1024 * 1024);
    let script = Script::new([vec![say(&answer), ended(false)]]);
    let mut native = receipts();
    native.goals.input_max_bytes = usize::MAX;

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
