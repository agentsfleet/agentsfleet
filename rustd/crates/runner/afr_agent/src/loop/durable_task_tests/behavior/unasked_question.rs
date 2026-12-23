//! A question a step asked before the run was cut short. Out of time, the run
//! ends on it and the person is asked. Stopped, nobody is asked, so the task's
//! next input is an input and never the answer.

use std::time::Duration;

use afr_tools::catalog::{ASK_USER, UPDATE_PLAN};
use tokio_util::sync::CancellationToken;

use super::recovery::{first_messages, user_text_count};
use super::recovery_fixture::*;
use super::*;

const QUESTION: &str = "Ship to prod?";
const ASKING: &str = "ask-prod";

/// One step that asks, then makes a call that never answers.
fn asks_then_hangs() -> Script {
    let question = serde_json::json!({ "question": QUESTION });
    Script::new([vec![
        call(ASKING, ASK_USER.name(), question),
        call("hangs", UPDATE_PLAN.name(), serde_json::json!({})),
        ended(false),
    ]])
}

/// Runs that step until its budget runs out, or until `stopped_after`.
async fn cut_short(stopped_after: Option<Duration>) -> crate::Result<crate::RunOutput> {
    let stop = CancellationToken::new();
    let stopping = async {
        if let Some(wait) = stopped_after {
            tokio::time::sleep(wait).await;
            stop.cancel();
        }
    };
    let tools = [ASK_USER.name(), UPDATE_PLAN.name()];
    let (script, native) = (asks_then_hangs(), receipts());
    let hanging = vec![Canned::boxed(&UPDATE_PLAN, "")];
    let running = execute_until(&stop, hanging, &script, &native, (None, &tools, None));
    tokio::join!(running, stopping).0
}

#[tokio::test(start_paused = true)]
async fn a_run_out_of_time_after_it_asked_ends_on_the_question() -> crate::Result<()> {
    let output = cut_short(None).await?;

    assert!(
        matches!(output.result.outcome, crate::ResultOutcome::Waiting),
        "{:?}",
        output.result.outcome
    );
    assert_eq!(output.result.content, QUESTION);
    assert!(
        output.recovery.is_some(),
        "the task resumes from its answer"
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn an_input_after_a_stop_never_answers_a_question_nobody_was_asked() -> crate::Result<()> {
    let output = cut_short(Some(Duration::from_secs(1))).await?;
    assert!(matches!(
        output.result.outcome,
        crate::ResultOutcome::Failed(_)
    ));
    let saved = output.recovery.ok_or_else(crate::decision::unavailable)?;

    let mut native = receipts();
    native.inputs = vec![accepted(ITEM, 1)];
    let resumed = Script::new([vec![say("Tests kept."), ended(false)]]);
    let tools = [ASK_USER.name()];
    execute_with_tools(&resumed, &native, Some(&saved), &tools, None).await?;

    let messages = first_messages(&resumed)?;
    let asked = messages.iter().find_map(|message| match message {
        guffbolt::Message::ToolResult { call_id, parts } if call_id == ASKING => Some(parts),
        _other => None,
    });
    assert_eq!(
        asked.map(Vec::as_slice),
        Some(
            &[guffbolt::Part::text(
                "[interrupted] the run was stopped before the person was asked this"
            )][..]
        )
    );
    let steered = "Preserve the existing tests";
    assert!(
        user_text_count(&messages, steered) > 0,
        "the input reads as an input: {messages:?}"
    );
    Ok(())
}
