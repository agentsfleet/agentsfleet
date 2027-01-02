//! What the verifier reads of tools that actually ran in its completed group.
use super::*;

#[tokio::test]
async fn goal_evidence_pairs_each_tool_result_with_the_call_that_returned_it() -> crate::Result<()>
{
    let store = &afr_tools::catalog::MEMORY_STORE;
    let recall = &afr_tools::catalog::MEMORY_RECALL;
    let script = Script::new([
        vec![
            call(
                "write",
                store.name(),
                serde_json::json!({"key": "count-to-three", "content": "three"}),
            ),
            call(
                "read",
                recall.name(),
                serde_json::json!({"query": "count-to-three"}),
            ),
            ended(false),
        ],
        vec![ended(false)],
    ]);
    let engine = super::super::super::tests::engine(
        vec![
            Canned::boxed(store, "stored count-to-three"),
            Canned::boxed(recall, "count-to-three (note): three"),
        ],
        &script,
    );
    let this_run = assigned_run(&[store.name(), recall.name()], 16_384);
    let native = goals([evaluation("DONE", Some(1.0), 1.0)]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let _output = run(&engine, &this_run, &native, &prepared).await?;
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(requests.len(), 1);
    let request = requests.first().ok_or_else(crate::decision::unavailable)?;
    let group = request
        .evidence
        .get("completed_group")
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(
        group,
        &serde_json::json!([
            {"role": "assistant", "text": "", "calls": [
                {"call_id": "write", "name": "memory_store", "arguments": {"key": "count-to-three", "content": "three"}},
                {"call_id": "read", "name": "memory_recall", "arguments": {"query": "count-to-three"}}
            ]},
            {"role": "tool", "call_id": "write", "name": "memory_store", "output": "stored count-to-three"},
            {"role": "tool", "call_id": "read", "name": "memory_recall", "output": "count-to-three (note): three"}
        ])
    );
    Ok(())
}

async fn run_hosted_tools(
    tools: &[&str],
    steps: impl IntoIterator<Item = Vec<guffbolt::Chunk>>,
    replies: impl IntoIterator<Item = DecisionEvaluation>,
) -> crate::Result<(crate::RunOutput, Vec<DecisionReservationInput>)> {
    let script = Script::new(steps);
    let (transport, _sent) = af_egress::testing::RecordingTransport::replying(200, "");
    let engine = crate::Loop::new(
        afr_tools::Catalog::hosted(std::sync::Arc::new(transport)),
        script.replay(),
    );
    let this_run = assigned_run(tools, 16_384);
    let native = goals(replies);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let requests = native
        .requests
        .into_inner()
        .expect("fixture mutex is unpoisoned");
    Ok((output, requests))
}

#[tokio::test]
async fn the_second_goal_check_can_verify_the_real_memory_read_without_replaying_the_write()
-> crate::Result<()> {
    let (write, read) = (
        afr_tools::catalog::MEMORY_STORE.name(),
        afr_tools::catalog::MEMORY_RECALL.name(),
    );
    let steps = [
        vec![
            call(
                "write",
                write,
                serde_json::json!({"key": "count-to-three", "content": "three"}),
            ),
            ended(false),
        ],
        vec![ended(false)],
        vec![
            call("read", read, serde_json::json!({"query": "count-to-three"})),
            ended(false),
        ],
        vec![ended(false)],
    ];
    let replies = [
        evaluation("CONTINUE", Some(1.0), 0.02),
        evaluation("DONE", Some(1.0), 0.97),
    ];
    let (output, requests) = run_hosted_tools(&[write, read], steps, replies).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    assert_eq!(requests.len(), 2);
    let group = requests
        .last()
        .and_then(|request| request.evidence.get("completed_group"))
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(
        group,
        &serde_json::json!([
            {"role":"assistant", "text":"", "calls":[{"call_id":"write", "name":"memory_store", "arguments":{"key":"count-to-three", "content":"three"}}]},
            {"role":"tool", "call_id":"write", "name":"memory_store", "output":"stored count-to-three"},
            {"role":"assistant", "text":"", "calls":[]},
            {"role":"user", "text":"[Source: harness]\nThe accepted task goal remains incomplete. Gather new evidence for the unmet statements before answering again. Read back the result or run the relevant check. Identify a missing prerequisite if you cannot verify it. Unmet statements: verified"},
            {"role":"assistant", "text":"", "calls":[{"call_id":"read", "name":"memory_recall", "arguments":{"query":"count-to-three"}}]},
            {"role":"tool", "call_id":"read", "name":"memory_recall", "output":"count-to-three (note): three"}
        ])
    );
    let executed: Vec<&str> = output.records.iter().map(|r| r.tool.as_ref()).collect();
    assert_eq!(executed, ["memory_store", "memory_recall"]);
    Ok(())
}

#[tokio::test]
async fn a_failed_tool_keeps_its_observed_output_under_its_own_name() -> crate::Result<()> {
    let tool = afr_tools::catalog::MEMORY_RECALL.name();
    let script = Script::new([
        vec![
            call("failed", tool, serde_json::json!({"query": 42})),
            ended(false),
        ],
        vec![ended(false)],
    ]);
    let (transport, _sent) = af_egress::testing::RecordingTransport::replying(200, "");
    let engine = crate::Loop::new(
        afr_tools::Catalog::hosted(std::sync::Arc::new(transport)),
        script.replay(),
    );
    let this_run = assigned_run(&[tool], 16_384);
    let native = goals([evaluation("DONE", Some(1.0), 0.0)]);
    let prepared = PreparedDurableTask {
        inputs: native.inputs.clone(),
        execution_deadline: native.inputs.execution_deadline,
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    // `DONE` with its statement unmet hands back to the fleet to keep working.
    assert_eq!(
        output.task.map(|report| report.disposition),
        Some(DurableTaskDisposition::Continue)
    );
    let observed = output
        .records
        .first()
        .ok_or_else(crate::decision::unavailable)?;
    assert_eq!(observed.status, af_wire::tool_detail::ItemStatus::Failed);
    assert!(!observed.output.is_empty());
    let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
    let result = requests
        .first()
        .and_then(|req| req.evidence.get("completed_group"))
        .and_then(serde_json::Value::as_array)
        .and_then(|group| group.last());
    assert_eq!(
        result,
        Some(&serde_json::json!({
            "role": "tool", "call_id": "failed", "name": tool, "output": observed.output
        }))
    );
    Ok(())
}
