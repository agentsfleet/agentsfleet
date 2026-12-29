//! Publication guard regressions execute the root loop and its real hosted tools.
use super::publication_fixture::{Publisher, publisher};
use super::*;
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use std::sync::Arc;

pub(super) async fn execute(
    script: &Script,
    native: &dyn RunVerbs,
    inputs: DurableTaskInputsResponse<'static>,
    agent: &dyn afr_guest_client::GuestAgent,
) -> crate::Result<crate::RunOutput> {
    let (transport, _) = af_egress::testing::RecordingTransport::replying(200, "");
    let engine = crate::Loop::new(
        afr_tools::Catalog::hosted(Arc::new(transport)),
        script.replay(),
    );
    let this_run = assigned_run(&[afr_tools::catalog::RUN_COMMAND.name()], 16_384);
    let prepared = PreparedDurableTask {
        execution_deadline: inputs.execution_deadline,
        inputs,
    };
    engine
        .run(AgentRun {
            workspace: crate::PreparedWorkspace::default(),
            browser: None,
            recovery: None,
            run: &this_run,
            prepared_durable_task: Some(&prepared),
            recovered_durable_task: None,
            recovered_turn: None,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::ready(agent),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: native,
            checkpoint: &crate::testing::Discard,
            inbox: &crate::testing::NoInbox,
            events: &|_| {},
            meter: &Meter::default(),
            stop: &tokio_util::sync::CancellationToken::new(),
        })
        .await
}

pub(super) fn publication_call() -> guffbolt::Chunk {
    call(
        "publish",
        "propose_change",
        serde_json::json!({"validation":["echo","checks passed"],"timeout_seconds":30}),
    )
}

pub(super) fn refusal(
    native: &Publisher,
    output: crate::RunOutput,
    expected: &str,
) -> crate::Result<()> {
    assert_eq!(
        native
            .published
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        0
    );
    assert_eq!(
        output
            .task
            .ok_or_else(crate::decision::unavailable)?
            .effect_watermark,
        0
    );
    let requests = native
        .goals
        .requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(requests.len(), 1);
    assert!(
        requests
            .first()
            .ok_or_else(crate::decision::unavailable)?
            .evidence
            .to_string()
            .contains(expected)
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn open_command_is_stopped_before_publication_and_requires_fresh_validation()
-> crate::Result<()> {
    let native = publisher();
    let script = Script::new([vec![
        call(
            "background",
            "run_command",
            serde_json::json!({"command_line":"tail -f build.log","wait_ms_before_async":50}),
        ),
        publication_call(),
        ended(false),
    ]]);
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("ready")]);
    let output = execute(&script, &native, native.goals.inputs.clone(), &agent).await?;
    assert_eq!(agent.spawned().len(), 1);
    assert_eq!(agent.killed(), [afr_guest_client::ProcessId::new(1)]);
    refusal(&native, output, "Open commands were stopped")?;
    Ok(())
}

#[tokio::test]
async fn malformed_native_repository_identity_refuses_before_candidate_capture() -> crate::Result<()>
{
    let mut native = publisher();
    if let Some(task) = native.goals.inputs.current_durable_task.as_mut()
        && let DurableTaskTarget::ExistingPr { repository, .. } = &mut task.target
    {
        "missing-owner".clone_into(repository);
    }
    let script = Script::new([vec![publication_call(), ended(false)]]);
    let agent = ScriptedGuest::new([]);
    let output = execute(&script, &native, native.goals.inputs.clone(), &agent).await?;
    assert_eq!(agent.spawned().len(), 0);
    refusal(&native, output, "Native repository identity is invalid")?;
    Ok(())
}
