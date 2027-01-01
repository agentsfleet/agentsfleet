//! A completed group goes to its goal assessment whole; only a refusal of its
//! size buys a summary that retains whole-group provenance.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::*;

pub(super) const SUMMARY: &str =
    "The investigation produced evidence; validation is still pending.";

/// A decision model that reads `bytes` of state and questions whole.
pub(super) fn reading(bytes: u32, native: &mut Goals, this_run: &mut af_wire::run::RunPayload<'_>) {
    native.input_max_bytes = usize::try_from(bytes).expect("fixture limit fits usize");
    if let Some(decision) = this_run.decision.as_mut() {
        decision.profile.input_max_bytes = bytes;
    }
}

#[tokio::test]
async fn raw_evidence_within_the_models_limit_is_sent_whole() -> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let script = Script::new([
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![ended(false)],
    ]);
    let engine = super::super::super::tests::engine(
        vec![Canned::boxed(tool, &"evidence ".repeat(1400))],
        &script,
    );
    let this_run = assigned_run(&[tool.name()], 65_536);
    let native = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Waiting
    );
    // Past the retired 8 KiB threshold, within the fixture model's 24 KiB.
    let whole = canonical(1400);
    assert!(whole.len() > 8 * 1024);
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(requests.len(), 1);
    let sent = requests.first().ok_or_else(crate::decision::unavailable)?;
    assert_eq!(
        sent.evidence,
        serde_json::from_str::<serde_json::Value>(&whole)?
    );
    assert_eq!(sent.retry_of, None);
    // No summarising model call followed the boundary answer.
    assert_eq!(script.sent().len(), 2);
    assert!(output.recovery.is_some());
    Ok(())
}

#[tokio::test]
async fn evidence_past_the_models_limit_is_summarised_and_retried() -> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let script = Script::new([
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![ended(false)],
        vec![say(SUMMARY), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(
        vec![Canned::boxed(tool, &"evidence ".repeat(1400))],
        &script,
    );
    let mut this_run = assigned_run(&[tool.name()], 65_536);
    let mut native = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    reading(8192, &mut native, &mut this_run);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Waiting
    );
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    // Raw evidence exceeds profile.input_max_bytes locally: skip the doomed upload
    // and send only the semantic summary with exact whole-group digest & size.
    assert_eq!(requests.len(), 1);
    let summary = requests.first().ok_or_else(crate::decision::unavailable)?;
    assert_complete_summary(&summary.evidence, 1400);
    assert_eq!(summary.retry_of, None);
    let sent = script.sent();
    assert_eq!(sent.len(), 3);
    assert!(sent.last().is_some_and(|request| {
        request.tools.is_empty()
            && !request.single_attempt
            && request
                .instructions
                .contains("Do not declare the task complete")
    }));
    assert!(output.recovery.is_some());
    Ok(())
}

#[tokio::test]
async fn envelope_overflow_at_daemon_falls_back_to_summary_reusing_digest() -> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let script = Script::new([
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![ended(false)],
        vec![say(SUMMARY), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(
        vec![Canned::boxed(tool, &"evidence ".repeat(1400))],
        &script,
    );
    // Raw evidence (12.7 KB) fits profile's 24 KB locally, but daemon rejects
    // the combined state + questions envelope (simulated by native.input_max_bytes = 8192).
    let this_run = assigned_run(&[tool.name()], 65_536);
    let mut native = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    native.input_max_bytes = 8192;
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Waiting
    );
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(requests.len(), 2);
    let whole = requests.first().ok_or_else(crate::decision::unavailable)?;
    let summary = requests.get(1).ok_or_else(crate::decision::unavailable)?;
    assert_eq!(
        whole.evidence,
        serde_json::from_str::<serde_json::Value>(&canonical(1400))?
    );
    assert_complete_summary(&summary.evidence, 1400);
    assert_ne!(whole.operation_id, summary.operation_id);
    Ok(())
}

#[tokio::test]
async fn empty_oversized_or_tool_bearing_summary_blocks_goal_assessment() -> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    // Oversize raw evidence is skipped locally; only an oversize summary hits
    // the daemon and is refused, while empty/tool-bearing summaries never leave.
    let unusable = "the task's goal check could not run, because this run's work could not be summarised for it";
    for (summary_steps, requests, expected_sent) in [
        (
            vec![vec![say("  "), ended(false)], vec![say("  "), ended(false)]],
            0,
            4,
        ),
        (vec![vec![say(&"x".repeat(9000)), ended(false)]], 1, 3),
        (
            vec![vec![
                call("not-allowed", tool.name(), serde_json::json!({})),
                ended(false),
            ]],
            0,
            3,
        ),
    ] {
        let mut steps = vec![
            vec![
                call("plan", tool.name(), serde_json::json!({})),
                ended(false),
            ],
            vec![ended(false)],
        ];
        steps.extend(summary_steps);
        let script = Script::new(steps);
        let engine = super::super::super::tests::engine(
            vec![Canned::boxed(tool, &"evidence ".repeat(1400))],
            &script,
        );
        let mut this_run = assigned_run(&[tool.name()], 65_536);
        let mut native = goals([]);
        reading(8192, &mut native, &mut this_run);
        let prepared = PreparedDurableTask {
            execution_deadline: native.inputs.execution_deadline,
            inputs: native.inputs.clone(),
        };
        let output = run(&engine, &this_run, &native, &prepared).await?;
        assert!(output.task.is_none());
        assert!(output.recovery.is_some());
        let detail = unusable.into();
        let failed = crate::Failure {
            class: None,
            detail,
        };
        assert_eq!(output.result.outcome, crate::ResultOutcome::Failed(failed));
        let asked = native.requests.lock().expect("fixture mutex is unpoisoned");
        assert_eq!(asked.len(), requests);
        assert_eq!(script.sent().len(), expected_sent);
    }
    Ok(())
}

// Value: protects=transient empty summary replies (`text_bytes=0`) on large
// contexts; fails_when=one blank reply kills the goal check without retrying;
// seam=summarised_evidence retry path through the durable-task loop.
#[tokio::test]
async fn empty_first_summary_retries_once_and_succeeds() -> crate::Result<()> {
    let capture = af_core::test_util::trace::Capture::install();
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let script = Script::new([
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![ended(false)],
        vec![say("   "), ended(false)],
        vec![say(SUMMARY), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(
        vec![Canned::boxed(tool, &"evidence ".repeat(1400))],
        &script,
    );
    let mut this_run = assigned_run(&[tool.name()], 65_536);
    let mut native = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    reading(8192, &mut native, &mut this_run);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Waiting
    );
    let sent = script.sent();
    assert_eq!(sent.len(), 4);
    assert_ne!(
        sent.get(2).and_then(|req| req.messages.last()),
        sent.get(3).and_then(|req| req.messages.last()),
        "empty-summary retry must vary its directive"
    );
    assert_eq!(
        native
            .requests
            .lock()
            .expect("fixture mutex is unpoisoned")
            .len(),
        1
    );
    assert!(capture.events().iter().any(|ev| {
        ev.field("event") == Some("task_summary_retried")
            && ev.field("reason") == Some("empty")
            && ev.field("attempt") == Some("2")
    }));
    Ok(())
}

#[tokio::test]
async fn expiring_slice_assesses_continuation_before_starting_another_action() -> crate::Result<()>
{
    let script = Script::new([]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let mut native = goals([evaluation("CONTINUE", Some(1.0), 0.0)]);
    native.inputs.execution_deadline = Some(af_core::clock::after(
        af_core::clock::now(),
        std::time::Duration::from_secs(150),
    ));
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .disposition,
        DurableTaskDisposition::Continue
    );
    assert_eq!(output.result.content, "continuing");
    assert!(script.sent().is_empty());
    assert!(output.recovery.is_some());
    assert_eq!(
        native
            .requests
            .lock()
            .expect("fixture mutex is unpoisoned")
            .len(),
        1
    );
    Ok(())
}

/// Independent literal bytes of this fixture's complete two-message group.
/// Do not call the production evidence builder: dropping or reordering a member must fail.
fn canonical(repeats: usize) -> String {
    [
        r#"{"answer":"","completed_group":[{"role":"assistant","text":"","calls":[{"call_id":"plan","name":"update_plan","arguments":{}}]},{"role":"tool","call_id":"plan","name":"update_plan","output":""#,
        &"evidence ".repeat(repeats),
        r#""}]}"#,
    ].concat()
}

fn assert_complete_summary(evidence: &serde_json::Value, repeats: usize) {
    assert_eq!(
        evidence.get("summary").and_then(serde_json::Value::as_str),
        Some(SUMMARY)
    );
    assert_eq!(
        evidence.get("summary_is_semantic_evidence"),
        Some(&serde_json::json!(true))
    );
    let canonical = canonical(repeats);
    assert_eq!(
        evidence["complete_group_bytes"],
        serde_json::json!(canonical.len())
    );
    assert_eq!(
        evidence["complete_group_sha256"],
        serde_json::json!(af_core::etag::sha256_hex(canonical.as_bytes()))
    );
    assert_eq!(
        evidence
            .get("complete_group_sha256")
            .and_then(serde_json::Value::as_str)
            .map(str::len),
        Some(64)
    );
}
