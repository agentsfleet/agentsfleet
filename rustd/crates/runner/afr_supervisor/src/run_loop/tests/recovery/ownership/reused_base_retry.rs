//! Verifies reused-base vanished-chunk retry (both boundary and final capture)
//! and `Run` subagent workspace preparation and share overlay capture.

use std::collections::BTreeMap;
use std::sync::{Mutex, atomic::AtomicBool};

use af_wire::durable_task::{
    CheckpointCipher, CheckpointCommitInput, CheckpointObject, CheckpointObjectStatus,
    CheckpointObjectsInput, CheckpointObjectsPage, CheckpointPageInput, CheckpointPlanInput,
};
use af_wire::subagent_verb::{SubagentContext, WorkspaceMode};
use afr_agent::{RecoverySave, RecoverySnapshot, RecoveryState};
use bytes::Bytes;

use super::cold_startup_tests::pass_clock_tick;
use super::final_capture_tests::{ending, report};
use super::prepare_tests::pull_request;
use super::*;
use crate::run_loop::recovery_boundary::{BoundaryOwner, Workspace};

const BASE_ID: &str = "019f0000-0000-7000-8000-000000000030";
const SAVE_ID: &str = "019f0000-0000-7000-8000-000000000031";
const PAGE_ID: &str = "019f0000-0000-7000-8000-000000000032";

fn missing_once_fixture(force_missing_next: Arc<AtomicBool>) -> Result<Fixture> {
    let stored: Arc<Mutex<BTreeMap<String, String>>> = Arc::default();
    Fixture::new(move |call| match call.verb {
        Verb::DurableTaskCheckpointPlan => {
            let input: CheckpointPlanInput = serde_json::from_slice(call.body.as_ref()?).ok()?;
            let mut plan = fixture::plan().ok()?;
            plan.mode = input.mode;
            plan.parent = input.parent;
            if input.mode == CheckpointMode::RetainBase {
                plan.base_commit_oid = input.commit_oid;
                plan.checkpoint_id = BASE_ID.to_owned();
            } else {
                plan.page_ids = vec![PAGE_ID.to_owned()];
                plan.manifest_root = None;
                plan.checkpoint_id = SAVE_ID.to_owned();
            }
            Some(test_support::json(&plan))
        }
        Verb::DurableTaskCheckpointAuthorizations => {
            let mut plan = fixture::plan().ok()?;
            plan.mode = CheckpointMode::RetainBase;
            plan.checkpoint_id = BASE_ID.to_owned();
            Some(test_support::json(&CheckpointAuthorizations {
                plan,
                objects: vec![],
            }))
        }
        Verb::DurableTaskCheckpointPage => Some(test_support::json(&fixture::page())),
        Verb::DurableTaskCheckpointPinRelease => Some(Answer::Reply(Bytes::new())),
        Verb::DurableTaskCheckpointPin => Some(test_support::json(&fixture::plan().ok()?.pin)),
        Verb::DurableTaskCheckpointObjectsRegister => {
            let input: CheckpointObjectsInput = serde_json::from_slice(call.body.as_ref()?).ok()?;
            let force_missing = force_missing_next.swap(false, Ordering::SeqCst);
            let mut map = stored.lock().ok()?;
            let items = input
                .objects
                .into_iter()
                .map(|plaintext| {
                    let key = format!("{}:{}:{}", plaintext.kind, plaintext.sha256, plaintext.size);
                    let next = map.len() + 0x40;
                    let id = map
                        .entry(key)
                        .or_insert_with(|| format!("019f0000-0000-7000-8000-{next:012x}"))
                        .clone();
                    let status = if force_missing && plaintext.kind == "file" {
                        CheckpointObjectStatus::Missing
                    } else {
                        CheckpointObjectStatus::Reused
                    };
                    CheckpointObject {
                        object_id: id,
                        repository: "api-only".to_owned(),
                        plaintext,
                        status,
                        cipher: CheckpointCipher::default(),
                        nonce: None,
                        data_key: None,
                        ciphertext_sha256: None,
                        ciphertext_length: None,
                        transfer: None,
                    }
                })
                .collect();
            Some(test_support::json(&CheckpointObjectsPage {
                items,
                next_cursor: None,
            }))
        }
        Verb::DurableTaskCheckpointPageWrite => {
            let input: CheckpointPageInput = serde_json::from_slice(call.body.as_ref()?).ok()?;
            Some(test_support::json(&input.contents))
        }
        Verb::DurableTaskCheckpointCommit => {
            let input: CheckpointCommitInput = serde_json::from_slice(call.body.as_ref()?).ok()?;
            let mut plan = fixture::plan().ok()?;
            plan.checkpoint_id = SAVE_ID.to_owned();
            plan.page_ids = vec![PAGE_ID.to_owned()];
            plan.manifest_root = Some(input.manifest_root);
            plan.history_digest = Some(input.history_digest);
            plan.covered_input_sequence = input.covered_input_sequence;
            plan.effect_watermark = input.effect_watermark;
            Some(test_support::json(&plan))
        }
        _ => None,
    })
}

async fn seed_and_land_fixture(
    workspace: &std::path::Path,
    force_missing: &Arc<AtomicBool>,
) -> Result<(Fixture, Box<dyn Sandbox>)> {
    let mut fixture = missing_once_fixture(Arc::clone(force_missing))?;
    // Disable build-cache classification to exercise the disabled branch in `capture_task_quiesce`.
    Arc::get_mut(&mut fixture.rig.lessee)
        .ok_or_else(|| error::config("shared lessee"))?
        .recovery
        .build_cache
        .enabled = false;

    let remote = fixture.rig.origins().join("acme/widget.git");
    test_support::repository(&remote);
    test_support::commit(&remote, "untouched.txt", "keep untouched\n");
    let head = test_support::head(&remote, "HEAD");
    pull_request(&mut fixture, &head)?;

    let (_engine, sandbox) = sandbox(workspace, Parking::Works).await?;
    let staged = fixture.rig.lessee.staging.stage(sandbox.id())?;
    fixture
        .rig
        .lessee
        .mirrors
        .land(
            crate::workspace_clone::Request {
                scope: ID,
                checkout: afr_tools::sandbox::Checkout {
                    provider: "github",
                    origin: None,
                    repository: "acme/widget",
                    owner: "acme",
                    name: "widget",
                    base: Some(test_support::FIXTURE_BRANCH),
                },
                token: "ghs_test",
                expected_head: Some(&head),
            },
            &staged,
            sandbox.agent(),
            &CancellationToken::new(),
        )
        .await?;
    Ok((fixture, sandbox))
}

#[tokio::test]
async fn reused_base_missing_chunk_retries_full_walk_for_boundary_and_final_capture() -> Result<()>
{
    let workspace = tempfile::tempdir()?;
    let force_missing = Arc::new(AtomicBool::new(false));
    let (fixture, sandbox) = seed_and_land_fixture(workspace.path(), &force_missing).await?;
    // A checkout in the same filesystem tick looks dirty and skips base reuse.
    pass_clock_tick().await?;

    let owner_cell = OnceLock::new();
    let run = fixture.run()?;
    run.prepare_recovery(sandbox.as_ref(), &fixture.build(&owner_cell))
        .await?;
    let state = owner_cell
        .get()
        .ok_or_else(|| error::config("recovery state missing"))?;

    // 1. Trigger vanished reused-base chunk on BoundaryOwner::capture -> retry_reused_base_capture.
    force_missing.store(true, Ordering::SeqCst);
    let cell = OnceLock::from(sandbox);
    let (_sink, mut boundary) = BoundaryOwner::new(
        &run,
        Workspace::Building {
            cell: &cell,
            recovery: &owner_cell,
        },
    );
    let task = fixture
        .prepared
        .inputs
        .current_durable_task
        .clone()
        .ok_or_else(|| error::config("fixture task missing"))?;
    let snap = RecoverySnapshot {
        run_id: fixture.run.run_id.to_string(),
        turn_id: fixture.run.event.turn_id.to_string(),
        fencing_token: fixture.run.fencing_token,
        file_permit: None,
        optional: false,
        state: RecoveryState::DurableTask(DurableTaskRecovery {
            task,
            history: Zeroizing::new(b"boundary-history".to_vec()),
            moved_head: None,
        }),
    };
    let saved = boundary
        .capture(snap)
        .await
        .map_err(|source| error::boundary("boundary retry", source))?;
    assert!(matches!(saved, RecoverySave::Committed(_)), "{saved:?}");

    // 2. Re-establish BASE_ID quiesce so capture_final also walks a delta and hits its fallback.
    pass_clock_tick().await?;
    let sb = cell
        .get()
        .ok_or_else(|| error::config("sandbox missing"))?
        .as_ref();
    let walked = sb
        .agent()
        .quiesce_walk(None, &mut tokio::io::sink())
        .await
        .map_err(|source| error::boundary("reseed quiesce", source))?;
    sb.agent()
        .quiesce_release(walked.quiesce, Some(BASE_ID))
        .await
        .map_err(|source| error::boundary("reseed release", source))?;
    pass_clock_tick().await?;
    force_missing.store(true, Ordering::SeqCst);
    let mut ended = ending(&fixture)?;
    run.capture_final(sb, Some(state), &mut ended).await;
    assert_eq!(
        report(&ended)?
            .task
            .as_ref()
            .and_then(|task| task.checkpoint_id.as_deref()),
        Some(SAVE_ID)
    );
    Ok(())
}

#[tokio::test]
async fn subagent_workspace_prepare_and_capture_overlay_cover_all_modes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (_engine, sandbox) = sandbox(root.path(), Parking::Works).await?;

    for mode in [
        WorkspaceMode::Inherit,
        WorkspaceMode::Branch,
        WorkspaceMode::Share,
    ] {
        let mut fixture = Fixture::new(|_| None)?;
        fixture.run.subagent = Some(SubagentContext {
            parent_lane_id: "019f0000-0000-7000-8000-000000000000".into(),
            lane_id: "019f0000-0000-7000-8000-000000000099".into(),
            role: "worker".into(),
            workspace_mode: mode,
            system_prompt: Some("Run checks.".into()),
            parent_checkpoint_id: None,
            share_branch: None,
        });
        let run = fixture.run()?;
        run.prepare_subagent_workspace(sandbox.as_ref()).await;
        let failed_ending =
            crate::run_loop::failed(af_wire::report::FailureClass::RunnerCrash, "not parkable");
        assert!(
            run.capture_share_overlay(None, &failed_ending)
                .await
                .is_none()
        );
    }
    Ok(())
}
