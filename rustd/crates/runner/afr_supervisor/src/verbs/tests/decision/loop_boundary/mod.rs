//! Real root execution receives decision authority only through the fenced HTTP client.
mod fixture;
use crate::run_loop::tests::recovery::model;
mod server;

use super::{CALL, FENCING, FencedVerbs, Host, RUN_ID};
use afr_agent::AgentEngine as _;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn native_pending_refused_and_stale_decisions_stop_root_without_completion() {
    for mode in ["issued", "unknown", "not_sent", "refused", "stale"] {
        exercise(mode).await;
    }
}

#[tokio::test]
async fn real_decision_client_preflight_is_receipted_before_root_can_use_it() {
    for mode in ["empty_credential", "invalid_header", "mismatched_receipt"] {
        exercise(mode).await;
    }
}

async fn exercise(mode: &'static str) {
    let mut server = server::Server::start(mode).await;
    let host = Host::new();
    let run_id = af_core::id::Uuid7::parse(RUN_ID).unwrap();
    let verbs = FencedVerbs::new(
        &server.plane,
        &run_id,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    let model = model::Model::default();
    let engine = afr_agent::Loop::new(afr_tools::Catalog::new(vec![]), model.clone());
    let run = fixture::payload();
    let inputs = fixture::inputs();
    let prepared = afr_agent::PreparedDurableTask {
        execution_deadline: inputs.execution_deadline,
        inputs,
    };
    let output = execute(&engine, &run, &prepared, &verbs, &host).await;
    assert_stopped(&output, &model);
    server.assert_calls().await;
    server.stop();
}

fn assert_stopped(output: &afr_agent::RunOutput, model: &model::Model) {
    assert_eq!(
        model.0.load(Ordering::SeqCst),
        1,
        "root outcome: {:?}",
        output.result.outcome
    );
    assert!(output.task.is_none());
    assert!(output.recovery.is_some());
    assert_eq!(output.result.content, "");
    assert_eq!(
        output.result.outcome,
        afr_agent::ResultOutcome::Failed(afr_agent::Failure {
            class: None,
            detail: "the task's goal check gave no usable answer".into(),
        })
    );
}

async fn execute(
    engine: &afr_agent::Loop,
    run: &af_wire::run::RunPayload<'_>,
    prepared: &afr_agent::PreparedDurableTask,
    verbs: &FencedVerbs<'_>,
    host: &Host,
) -> afr_agent::RunOutput {
    engine
        .run(afr_agent::AgentRun {
            uploads: &[],
            browser: None,
            recovery: None,
            run,
            prepared_durable_task: Some(prepared),
            recovered_durable_task: None,
            recovered_turn: None,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs,
            checkpoint: &afr_agent::testing::Discard,
            inbox: &afr_agent::testing::NoInbox,
            events: &|_| {},
            meter: &afr_agent::Meter::default(),
            stop: &host.stop,
        })
        .await
        .unwrap()
}
