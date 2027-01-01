//! The summary a goal check reads when the group is past the decision model's
//! input limit: how much it may write, how long it may take, and what a cut one
//! costs.

use std::time::Duration;

use super::evidence::{SUMMARY, reading};
use super::*;

/// The output limit of the fixture's model.
const MODEL_OUTPUT: u32 = 16_000;

/// A run whose one group the decision model refuses whole, its model then
/// answering `summaries`, silent for `delay` before each turn: what it reported
/// and every request it sent.
async fn summarised(
    summaries: Vec<Vec<guffbolt::Chunk>>,
    delay: Duration,
) -> crate::Result<(crate::RunOutput, Vec<crate::fixture::Sent>)> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let group = [
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![ended(false)],
    ];
    let script = Script::new(group.into_iter().chain(summaries)).slowed(delay);
    let canned = vec![Canned::boxed(tool, &"evidence ".repeat(1400))];
    let output = judged(canned, &[tool.name()], &script).await?;
    Ok((output, script.sent()))
}

/// The run `script` drives, holding `canned` under the names in `tools`, its
/// one group longer than the decision model reads.
async fn judged(
    canned: Vec<Box<afr_tools::CatalogTool>>,
    tools: &[&str],
    script: &Script,
) -> crate::Result<crate::RunOutput> {
    let engine = super::super::super::tests::engine(canned, script);
    let mut this_run = assigned_run(tools, 65_536);
    this_run.policy.inference = Some(af_wire::inference::ModelInference {
        api: af_wire::inference::InferenceApi::Responses,
        base_url: "https://model.fixture.test/v1".to_owned(),
        dialect: None,
        max_output_tokens: MODEL_OUTPUT,
        max_input_tokens: None,
        inputs: vec![af_wire::inference::InputKind::Text],
    });
    let mut native = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    reading(8192, &mut native, &mut this_run);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    run(&engine, &this_run, &native, &prepared).await
}

// Value: protects=a long run's goal check is not lost to a limit nobody set;
// fails_when=the summary is held to less than the model's own output limit, or
// a slow one is dropped; seam=the summary's own request and a paused clock.
#[tokio::test(start_paused = true)]
async fn a_summary_may_use_the_models_whole_output_and_the_runs_time() -> crate::Result<()> {
    let summaries = vec![vec![say(SUMMARY), ended(false)]];

    let (output, sent) = summarised(summaries, Duration::from_secs(45)).await?;

    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Waiting);
    let limits: Vec<_> = sent
        .iter()
        .map(|request| request.max_output_tokens)
        .collect();
    assert_eq!(limits.last(), Some(&Some(MODEL_OUTPUT)), "{limits:?}");
    Ok(())
}

// Value: protects=a person reads that the summary was slow, not that the work
// was; fails_when=the run's clock, ending inside the summary, names the run's
// time; seam=a summary still being written when the run's time ends.
#[tokio::test(start_paused = true)]
async fn a_summary_the_run_has_no_time_for_is_the_reason_it_gives() -> crate::Result<()> {
    let summaries = vec![vec![say(SUMMARY), ended(false)]];

    let (output, sent) = summarised(summaries, Duration::from_secs(170)).await?;

    assert_eq!(sent.len(), 3, "the summary was asked for");
    assert!(output.task.is_none());
    assert_eq!(
        output.result.outcome,
        stop_causes::failed(
            "the task's goal check could not run, because the summary of this run's work was not ready in time"
        )
    );
    Ok(())
}

// Value: protects=one cut summary does not block a task; fails_when=the first
// cut ends the run, or a second is retried again; seam=the calls the model
// receives and the run's own report.
#[tokio::test]
async fn a_cut_summary_is_asked_for_once_more() -> crate::Result<()> {
    let cut = || vec![say("partial evidence"), ended(true)];

    let whole = vec![cut(), vec![say(SUMMARY), ended(false)]];
    let records = af_core::test_util::trace::Capture::install();
    let (output, sent) = summarised(whole, Duration::ZERO).await?;
    let retried = records.only("task_summary_retried");
    assert_eq!(retried.field("attempt"), Some("2"));
    assert!(retried.field("run_id").is_some(), "{retried:?}");
    drop(records);
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Waiting);
    assert_eq!(sent.len(), 4);

    let (output, sent) = summarised(vec![cut(), cut()], Duration::ZERO).await?;
    assert!(output.task.is_none());
    assert!(output.recovery.is_some(), "the task keeps its progress");
    assert_eq!(sent.len(), 4);
    assert_eq!(
        output.result.outcome,
        stop_causes::failed(
            "the task's goal check could not run, because the summary of this run's work was cut off before it finished"
        )
    );
    Ok(())
}

// Value: protects=a goal check's summary is asked for within what the model
// really reads, once the model has said a request was longer than it looked;
// fails_when=the summary asks for its whole output over an input the plain
// estimate counts short, and is refused in turn; seam=a refused turn, the notes
// that shorten it, and the summary request that follows.
#[tokio::test]
async fn a_summary_after_a_refused_length_asks_for_no_more_than_fits() -> crate::Result<()> {
    use afr_tools::catalog::{MEMORY_RECALL, UPDATE_PLAN};

    let notes = serde_json::json!({"goal": "Repair", "constraints": [], "decisions": [],
        "completed": ["Planned"], "remaining": ["Check"], "references": []})
    .to_string();
    let used = |id: &str, tool: &afr_tools::Entry| {
        vec![call(id, tool.name(), serde_json::json!({})), ended(false)]
    };
    let turns = |refused: bool| {
        let shortened = refused.then(|| {
            [
                vec![],
                vec![say(&notes), crate::fixture::spent(100, 0, 5), ended(false)],
            ]
        });
        [used("plan", &UPDATE_PLAN), used("recall", &MEMORY_RECALL)]
            .into_iter()
            .chain(shortened.into_iter().flatten())
            .chain([vec![ended(false)], vec![say(SUMMARY), ended(false)]])
    };
    let mut asked = Vec::new();
    for refused in [false, true] {
        let mut script = Script::new(turns(refused));
        if refused {
            script = script.refusing(2, af_providers::testing::too_long);
        }
        let canned = vec![
            Canned::boxed(&UPDATE_PLAN, &"planned ".repeat(2_000)),
            Canned::boxed(&MEMORY_RECALL, &"evidence ".repeat(4_000)),
        ];
        let tools = [UPDATE_PLAN.name(), MEMORY_RECALL.name()];
        let output = judged(canned, &tools, &script).await?;
        let sent = script.sent();
        assert!(output.task.is_some(), "{refused}");
        asked.push(sent.last().and_then(|request| request.max_output_tokens));
    }

    let [plain, corrected] = asked.as_slice() else {
        unreachable!("two runs were driven");
    };
    assert_eq!(*plain, Some(MODEL_OUTPUT), "nothing was refused");
    assert!(corrected < plain, "{asked:?}");
    Ok(())
}

fn provider_400() -> DecisionEvaluation {
    DecisionEvaluation {
        call_id: PENDING.to_owned(),
        state: DecisionCallState::Unknown,
        recorded: None,
        failure: Some(DecisionReceipt::Unknown {
            cause: DecisionUnavailableCause::ProviderStatus {
                status: 400,
                retry_delay: DecisionRetryDelay::Unspecified,
            },
        }),
    }
}

// Value: protects=dense raw evidence rejected by the decision provider with
// HTTP 400 recovers via semantic summarisation instead of hard-stopping;
// fails_when=only 413 PAYLOAD_TOO_LARGE triggers summarisation; seam=raw 400
// receipt through assess_group into summarised_evidence.
#[tokio::test]
async fn raw_provider_400_falls_back_to_summary_and_succeeds() -> crate::Result<()> {
    let capture = af_core::test_util::trace::Capture::install();
    let script = Script::new([
        vec![say("Completed checks."), ended(false)],
        vec![say(SUMMARY), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 65_536);
    let native = goals([provider_400(), evaluation("DONE", Some(1.0), 1.0)]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests
            .get(1)
            .and_then(|req| req.evidence.get("summary_is_semantic_evidence")),
        Some(&serde_json::json!(true))
    );
    let sent = script.sent();
    assert_eq!(sent.len(), 2);
    let prompt_text = format!("{:?}", sent.get(1).and_then(|req| req.messages.last()));
    assert!(
        prompt_text.contains("12288 bytes") && prompt_text.contains("Completed checks."),
        "summary prompt must carry the byte budget and latest assistant reply: {prompt_text}"
    );
    assert!(capture.events().iter().any(|ev| {
        ev.field("event") == Some("task_evidence_summarised_after_refusal")
            && ev.field("http_status") == Some("400")
    }));
    Ok(())
}

// Value: protects=a persistent HTTP 400 even on the compact summary fails
// closed with REQUEST_REFUSED instead of looping; fails_when=a second 400
// retries again or hides the refusal reason; seam=assess_group second check.
#[tokio::test]
async fn summarised_provider_400_fails_closed_as_request_refused() -> crate::Result<()> {
    let script = Script::new([
        vec![say("Completed checks."), ended(false)],
        vec![say(SUMMARY), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 65_536);
    let native = goals([provider_400(), provider_400()]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert!(output.task.is_none());
    assert_eq!(
        output.result.outcome,
        stop_causes::failed(
            "we could not check whether the goal is met, because the check's model provider refused the request"
        )
    );
    assert_eq!(
        native
            .requests
            .lock()
            .expect("fixture mutex is unpoisoned")
            .len(),
        2
    );
    Ok(())
}

// Value: protects=multi-step CONTINUE runs whose raw evidence already hit HTTP
// 400 do not repeat doomed raw reservations on larger subsequent checks;
// fails_when=step 2 re-sends raw evidence after step 1's smaller raw 400;
// seam=Harness::raw_refused_min_bytes across CONTINUE in assess_group.
#[tokio::test]
async fn sticky_raw_refusal_skips_repeat_provider_400_on_subsequent_continue() -> crate::Result<()>
{
    let script = Script::new([
        vec![say("Step 1 checks done."), ended(false)],
        vec![say(SUMMARY), ended(false)],
        vec![say("Step 2 checks done with more detail."), ended(false)],
        vec![say(SUMMARY), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 65_536);
    let native = goals([
        provider_400(),
        evaluation("CONTINUE", Some(1.0), 0.0),
        evaluation("DONE", Some(1.0), 1.0),
    ]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    // Step 1: raw (400) + summary (CONTINUE). Step 2: summary only (DONE) — no 2nd raw 400!
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests
            .get(2)
            .and_then(|req| req.evidence.get("summary_is_semantic_evidence")),
        Some(&serde_json::json!(true))
    );
    Ok(())
}

// Value: protects=an external stop during summarisation ends as stopped without
// logging a false task_evidence_unavailable warning; fails_when=a cancelled
// summary reports Unassessed::Evidence; seam=CancellationToken in summary.
#[tokio::test(start_paused = true)]
async fn a_stop_during_summary_ends_as_stopped_without_evidence_warning() -> crate::Result<()> {
    let capture = af_core::test_util::trace::Capture::install();
    let stop = tokio_util::sync::CancellationToken::new();
    let script = Script::new([
        vec![say("Completed checks."), ended(false)],
        vec![say(SUMMARY), ended(false)],
    ])
    .slowed(Duration::from_secs(10));
    let mut native = recovery_fixture::receipts();
    native.goals = goals([provider_400()]);
    let running =
        recovery_fixture::execute_until(&stop, vec![], &script, &native, (None, &[], None));
    let stopping = async {
        tokio::time::sleep(Duration::from_secs(15)).await;
        stop.cancel();
    };
    let output = tokio::join!(running, stopping).0?;
    assert!(output.task.is_none());
    assert_eq!(
        output.result.outcome,
        stop_causes::failed("the run was stopped before it finished")
    );
    assert!(
        capture
            .events()
            .iter()
            .all(|ev| ev.field("event") != Some("task_evidence_unavailable"))
    );
    Ok(())
}
