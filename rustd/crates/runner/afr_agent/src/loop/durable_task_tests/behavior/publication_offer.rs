//! Whether a task run is offered `propose_change`, as its log line and its
//! instructions tell it.

use super::publication_fixture::*;
use super::*;
use af_core::test_util::trace::{Capture, CapturedEvent};

/// The line a run offered `propose_change` reads under `## Tool guidance`.
const GUIDANCE: &str = "Changes reach the bound pull request only through `propose_change` with a validation command; `git push` is refused.";

/// One answered group of a run holding `tools`, for `target` when the run has
/// a task; the offer events it logged and the instructions it sent.
#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn offer(
    tools: &[&'static afr_tools::catalog::Entry],
    target: Option<DurableTaskTarget>,
) -> crate::Result<(Vec<CapturedEvent>, String)> {
    let capture = Capture::install();
    let script = Script::new([vec![say("Looked."), ended(false)]]);
    let canned = tools
        .iter()
        .map(|tool| Canned::boxed(tool, "unused"))
        .collect();
    let engine = super::super::super::tests::engine(canned, &script);
    let names: Vec<&str> = tools.iter().map(|tool| tool.name()).collect();
    let mut native = publisher();
    let output = if let Some(target) = target {
        if let Some(task) = native.goals.inputs.current_durable_task.as_mut() {
            task.target = target;
        }
        let this_run = assigned_run(&names, 16_384);
        let prepared = PreparedDurableTask {
            execution_deadline: native.goals.inputs.execution_deadline,
            inputs: native.goals.inputs.clone(),
        };
        run(&engine, &this_run, &native, &prepared).await
    } else {
        let this_run = payload(&names, unbounded());
        let stop = tokio_util::sync::CancellationToken::new();
        Ok(super::super::super::tests::drive(&engine, &this_run, &stop)
            .await
            .0)
    };
    let _ran: crate::RunOutput = output?;
    let offers = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("task_publication_offered"))
        .collect();
    let instructions = script
        .sent()
        .first()
        .map_or_else(String::new, |sent| sent.instructions.clone());
    Ok((offers, instructions))
}

/// The bound pull request the publisher fixture names.
fn existing_pr() -> DurableTaskTarget {
    publisher()
        .goals
        .inputs
        .current_durable_task
        .map(|task| task.target)
        .expect("the publisher fixture names a task")
}

#[tokio::test]
async fn a_task_run_logs_whether_it_offers_propose_change() -> crate::Result<()> {
    let shell = &afr_tools::catalog::EXEC_COMMAND;
    for (tools, target, offered, withheld_by) in [
        (vec![shell], existing_pr(), "true", None),
        (vec![], existing_pr(), "false", Some("no_shell")),
        (
            vec![shell],
            DurableTaskTarget::ApiOnly,
            "false",
            Some("api_only"),
        ),
    ] {
        let (offers, _) = offer(&tools, Some(target.clone())).await?;
        let [logged] = offers.as_slice() else {
            return Err(crate::decision::unavailable());
        };
        assert_eq!(logged.field("offered"), Some(offered), "{logged:?}");
        assert_eq!(logged.field("withheld_by"), withheld_by, "{logged:?}");
        let kind = match target {
            DurableTaskTarget::ApiOnly => "api_only",
            DurableTaskTarget::ExistingPr { .. } => "existing_pr",
        };
        assert_eq!(logged.field("target_kind"), Some(kind));
        assert_eq!(logged.field("durable_task_id"), Some(SOURCE));
    }
    let (offers, _) = offer(&[shell], None).await?;
    assert!(
        offers.is_empty(),
        "a run with no task logs no offer: {offers:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_run_offered_propose_change_is_told_it_is_the_only_way_to_publish() -> crate::Result<()> {
    let shell = &afr_tools::catalog::EXEC_COMMAND;
    let (_, offered) = offer(&[shell], Some(existing_pr())).await?;
    assert!(offered.contains("## Tool guidance"), "{offered}");
    assert!(offered.contains(GUIDANCE), "{offered}");
    for target in [DurableTaskTarget::ApiOnly, existing_pr()] {
        let tools: &[&'static afr_tools::catalog::Entry] = match target {
            DurableTaskTarget::ApiOnly => &[shell],
            DurableTaskTarget::ExistingPr { .. } => &[],
        };
        let (_, withheld) = offer(tools, Some(target)).await?;
        assert!(!withheld.contains("propose_change"), "{withheld}");
        assert!(!withheld.contains("`git push` is refused"), "{withheld}");
    }
    Ok(())
}
