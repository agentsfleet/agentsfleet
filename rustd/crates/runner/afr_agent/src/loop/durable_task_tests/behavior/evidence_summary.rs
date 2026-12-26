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
    let engine = super::super::super::tests::engine(
        vec![Canned::boxed(tool, &"evidence ".repeat(1400))],
        &script,
    );
    let mut this_run = assigned_run(&[tool.name()], 65_536);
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
    let output = run(&engine, &this_run, &native, &prepared).await?;
    Ok((output, script.sent()))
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
    let (output, sent) = summarised(whole, Duration::ZERO).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Waiting);
    assert_eq!(sent.len(), 4);

    let (output, sent) = summarised(vec![cut(), cut()], Duration::ZERO).await?;
    assert!(output.task.is_none());
    assert!(output.recovery.is_some(), "the task keeps its progress");
    assert_eq!(sent.len(), 4);
    assert_eq!(
        output.result.outcome,
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the task's goal check could not run, because the summary of this run's work was cut off before it finished".into(),
        })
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
        let engine = super::super::super::tests::engine(
            vec![
                Canned::boxed(&UPDATE_PLAN, &"planned ".repeat(2_000)),
                Canned::boxed(&MEMORY_RECALL, &"evidence ".repeat(4_000)),
            ],
            &script,
        );
        let mut this_run = assigned_run(&[UPDATE_PLAN.name(), MEMORY_RECALL.name()], 65_536);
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
        let output = run(&engine, &this_run, &native, &prepared).await?;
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
