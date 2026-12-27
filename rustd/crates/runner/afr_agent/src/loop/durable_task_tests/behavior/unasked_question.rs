//! A question a step asked before the run was cut short. Out of time, the run
//! ends on it and the person is asked. Stopped, nobody is asked, so the task's
//! next input is an input and never the answer.

use std::time::Duration;

use afr_tools::ToolContext;
use afr_tools::catalog::{ASK_USER, REQUEST_ACCESS, RUN_COMMAND, UPDATE_PLAN};
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use tokio_util::sync::CancellationToken;

use super::recovery::{first_messages, user_text_count};
use super::recovery_fixture::*;
use super::*;

const QUESTION: &str = "Ship to prod?";
const ASKING: &str = "ask-prod";

/// `request_access` as it answers once a person has been asked.
#[derive(Debug)]
struct AccessAsked(serde_json::Value);

impl Describe for AccessAsked {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: REQUEST_ACCESS.name(),
            description: "",
            parameters: &self.0,
        }
    }
}

impl<'call, 'run> Tool<ToolContext<'call, 'run>> for AccessAsked {
    fn call<'a>(
        &'a self,
        _arguments: &'a serde_json::Value,
        _cx: ToolContext<'call, 'run>,
    ) -> ToolFuture<'a>
    where
        ToolContext<'call, 'run>: 'a,
    {
        Box::pin(std::future::ready(ToolOutput::asks("May I use it?")))
    }
}

/// Runs one step that calls `asking`, which `canned` answers when it is no
/// tool of the loop's own, then a tool that never answers, until its budget
/// runs out, or until `stopped_after`.
async fn cut_short(
    asking: &str,
    mut canned: Vec<Box<afr_tools::CatalogTool>>,
    stopped_after: Option<Duration>,
) -> crate::Result<crate::RunOutput> {
    let stop = CancellationToken::new();
    let stopping = async {
        if let Some(wait) = stopped_after {
            tokio::time::sleep(wait).await;
            stop.cancel();
        }
    };
    let question = serde_json::json!({ "question": QUESTION });
    let script = Script::new([vec![
        call(ASKING, asking, question),
        call("hangs", UPDATE_PLAN.name(), serde_json::json!({})),
        ended(false),
    ]]);
    let (tools, native) = ([asking, UPDATE_PLAN.name()], receipts());
    canned.push(Canned::boxed(&UPDATE_PLAN, ""));
    let running = execute_until(&stop, canned, &script, &native, (None, &tools, None));
    tokio::join!(running, stopping).0
}

/// What call [`ASKING`] reads in the run that takes up `saved` with an input
/// waiting, and every message that run sends first.
async fn resumed(
    saved: &crate::DurableTaskRecovery,
) -> crate::Result<(Vec<guffbolt::Part>, Vec<guffbolt::Message>)> {
    let mut native = receipts();
    native.inputs = vec![accepted(ITEM, 1)];
    let script = Script::new([vec![say("Tests kept."), ended(false)]]);
    execute_with_tools(&script, &native, Some(saved), &[ASK_USER.name()], None).await?;
    let messages = first_messages(&script)?;
    let read = messages.iter().find_map(|message| match message {
        guffbolt::Message::ToolResult { call_id, parts } if call_id == ASKING => {
            Some(parts.clone())
        }
        _other => None,
    });
    Ok((read.unwrap_or_default(), messages))
}

#[tokio::test(start_paused = true)]
async fn a_run_out_of_time_after_it_asked_ends_on_the_question() -> crate::Result<()> {
    let output = cut_short(ASK_USER.name(), Vec::new(), None).await?;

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
    let output = cut_short(ASK_USER.name(), Vec::new(), Some(Duration::from_secs(1))).await?;
    assert!(matches!(
        output.result.outcome,
        crate::ResultOutcome::Failed(_)
    ));
    let saved = output.recovery.ok_or_else(crate::decision::unavailable)?;

    let (read, messages) = resumed(&saved).await?;

    assert_eq!(
        read,
        [guffbolt::Part::text(
            "[interrupted] The run stopped before anyone saw this question. Ask it again if you \
             still need the answer."
        )]
    );
    let steered = "Preserve the existing tests";
    assert!(
        user_text_count(&messages, steered) > 0,
        "the input reads as an input: {messages:?}"
    );
    Ok(())
}

/// An access request is put to a person by the call itself, so a stop after
/// it never says that nobody saw it.
#[tokio::test(start_paused = true)]
async fn an_access_request_a_stop_cut_short_is_not_said_to_be_unseen() -> crate::Result<()> {
    let access = AccessAsked(serde_json::json!({"type": "object"}));
    let canned: Vec<Box<afr_tools::CatalogTool>> = vec![Box::new(access)];
    let stopped_after = Some(Duration::from_secs(1));
    let output = cut_short(REQUEST_ACCESS.name(), canned, stopped_after).await?;
    let saved = output.recovery.ok_or_else(crate::decision::unavailable)?;

    let (read, _messages) = resumed(&saved).await?;

    assert_eq!(
        read,
        [guffbolt::Part::text(
            "[interrupted] The run stopped while it waited on this access request. Check whether \
             it was granted before you ask again."
        )]
    );
    Ok(())
}

// Value: protects=slice-budget exhaustion mid-work yields cleanly as `Continue`
// so the daemon keeps the durable task `Ready` instead of hard-blocking (`DT05`),
// while an external stop still ends failed as stopped; fails_when=slice overrun
// drops the report or external stop fabricates a continuation report.
#[tokio::test(start_paused = true)]
async fn a_run_cut_short_says_whether_its_time_ran_out_or_it_was_stopped() -> crate::Result<()> {
    let overrun = cut_short(
        RUN_COMMAND.name(),
        vec![Canned::boxed(&RUN_COMMAND, "ok")],
        None,
    )
    .await?;
    assert_eq!(
        overrun.result.outcome,
        crate::ResultOutcome::Completed(crate::Completed)
    );
    let report = overrun
        .task
        .as_ref()
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Continue);
    assert_eq!(report.decision_call_id, None);
    assert!(
        overrun.recovery.is_some(),
        "slice overrun keeps recovery for the next slice"
    );

    let stopped = cut_short(
        RUN_COMMAND.name(),
        vec![Canned::boxed(&RUN_COMMAND, "ok")],
        Some(Duration::from_secs(1)),
    )
    .await?;
    assert_eq!(
        stopped.result.outcome,
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the run was stopped before it finished".into(),
        })
    );
    assert!(stopped.task.is_none());
    Ok(())
}
