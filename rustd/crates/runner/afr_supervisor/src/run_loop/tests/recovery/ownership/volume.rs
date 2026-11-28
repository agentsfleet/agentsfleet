//! A sandbox that keeps its workspace as a volume saves a task's chunks:
//! its final checkpoint reads a quiesce, never an export, covers its
//! retained base, and tells the volume what committed.

use super::final_capture_tests::{ending, owner, report, serving};
use super::prepare_tests::{pull_request, retained};
use super::*;
use crate::recovery::RetainedBlock;
use crate::run_loop::tests::recovery::{CHECKPOINT, server::Server};
use crate::test_support::FakeVolume;
use af_chunk_store::ResolvedBlocks;
use af_wire::durable_task::CheckpointBlock;

/// A fake volume holding a chunk at each of `chunks`, and a sandbox of it
/// whose guest agent serves no workspace, so an export would be refused.
async fn volume(chunks: &[(u64, usize)]) -> Result<(Arc<FakeVolume>, Box<dyn Sandbox>)> {
    let volume = Arc::new(FakeVolume::default());
    let held = chunks.iter().map(|(index, size)| (*index, vec![7; *size]));
    *volume
        .chunks
        .lock()
        .map_err(|_poisoned| error::config("volume poisoned"))? = held.collect();
    let engine = FakeEngine {
        toolbox: Some(api_toolbox()),
        volume: Some(Arc::clone(&volume)),
        ..FakeEngine::default()
    };
    let sandbox = engine
        .sandbox()
        .await
        .map_err(|source| error::boundary("fixture sandbox", source))?;
    Ok((volume, sandbox))
}

/// The blocks the last page the server was written lists, by place and size.
fn listed(server: &Server) -> Result<Vec<(u64, u64)>> {
    let archive = server
        .archive
        .lock()
        .map_err(|_poisoned| error::config("archive poisoned"))?;
    let page = archive.page.as_ref();
    let page = page.ok_or_else(|| error::config("no page was written"))?;
    let blocks = page.blocks.iter();
    Ok(blocks.map(|block| (block.index, block.size)).collect())
}

fn expecting(server: &Server, chunks: u32) -> Result<()> {
    server
        .archive
        .lock()
        .map_err(|_poisoned| error::config("archive poisoned"))?
        .chunks = chunks;
    Ok(())
}

/// The parent each quiesce of a volume was asked for, or what each release
/// was told committed.
type Told = Vec<Option<Uuid7>>;

fn asked(volume: &FakeVolume) -> Result<(Told, Told)> {
    let poisoned = |_poisoned| error::config("volume poisoned");
    let asked = volume.asked.lock().map_err(poisoned)?.clone();
    let poisoned = |_poisoned| error::config("volume poisoned");
    Ok((asked, volume.released.lock().map_err(poisoned)?.clone()))
}

/// With no save of this run to build on, the final checkpoint is the whole
/// volume: every chunk the quiesce yields, zeros over the chunk of the
/// retained base it leaves out, and the volume told the generation.
#[tokio::test]
async fn a_final_capture_of_a_volume_saves_its_chunks_and_covers_its_base() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    let server = serving(&mut fixture).await?;
    expecting(&server, 3)?;
    let (volume, sandbox) = volume(&[(3, 16), (9, 5)]).await?;
    let mut state = owner();
    state.retained.blocks = vec![RetainedBlock { index: 0, size: 16 }];
    let mut ending = ending(&fixture)?;

    fixture
        .run()?
        .capture_final(sandbox.as_ref(), Some(&state), &mut ending)
        .await;

    let task = report(&ending)?.task.as_ref();
    let task = task.ok_or_else(|| error::config("task report missing"))?;
    assert_eq!(task.checkpoint_id.as_deref(), Some(CHECKPOINT));
    assert_eq!(listed(&server)?, [(0, 16), (3, 16), (9, 5)]);
    let committed = Some(Uuid7::parse(CHECKPOINT)?);
    assert_eq!(asked(&volume)?, (vec![None], vec![committed]));
    server.stop();
    Ok(())
}

/// The lineage of the task's current checkpoint makes the final checkpoint a
/// delta on it; a lineage of any other generation is not built on.
#[tokio::test]
async fn a_final_capture_of_a_volume_is_a_delta_on_the_tasks_last_save() -> Result<()> {
    let head = Uuid7::parse(ID)?;
    let mut saved = ResolvedBlocks::default();
    saved.apply(CheckpointBlock {
        index: 0,
        size: 16,
        sha256: af_core::etag::sha256_hex(&[7; 16]),
        object: ID.to_owned(),
    });
    let lineage = Lineage::of_blocks(head.clone(), &saved, 0);
    for (current, parent, chunks) in [(Some(ID), Some(head.clone()), 2), (None, None, 1)] {
        let mut fixture = Fixture::new(|_| None)?;
        let server = serving(&mut fixture).await?;
        expecting(&server, chunks)?;
        let (volume, sandbox) = volume(&[(9, 5)]).await?;
        *volume
            .base
            .lock()
            .map_err(|_poisoned| error::config("volume poisoned"))? = Some(head.clone());
        let ended = owner().ended_on(Some(lineage.clone())).ended_on(None);
        let mut ending = ending(&fixture)?;
        if let Ending::Ran { output, .. } = &mut ending
            && let Some(recovery) = output.recovery.as_mut()
        {
            recovery.task.checkpoint_id = current.map(Into::into);
        }

        fixture
            .run()?
            .capture_final(sandbox.as_ref(), Some(&ended), &mut ending)
            .await;

        assert_eq!(listed(&server)?, [(9, 5)], "only what the quiesce fixed");
        let committed = Some(Uuid7::parse(CHECKPOINT)?);
        assert_eq!(asked(&volume)?, (vec![parent], vec![committed]));
        server.stop();
    }
    Ok(())
}

/// A volume no quiesce can hold blocks the task: nothing is exported in its
/// place.
#[tokio::test]
async fn a_volume_that_cannot_be_held_blocks_the_task() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    let server = serving(&mut fixture).await?;
    let engine = FakeEngine {
        volume: Some(Arc::new(FakeVolume::default())),
        ..FakeEngine::default()
    };
    let sandbox = engine
        .sandbox()
        .await
        .map_err(|source| error::boundary("fixture sandbox", source))?;
    let mut ending = ending(&fixture)?;
    let state = owner();

    let taken = Taken::in_sandbox(sandbox.environment());
    assert!(
        taken.is_none(),
        "a sandbox rooted on the host has no toolbox"
    );
    let run = fixture.run()?;
    let held = TaskWorkspace::hold(&run, &*sandbox, None).await;
    assert!(held.is_err(), "a quiesce skipped is no hold");
    fixture
        .run()?
        .capture_final(sandbox.as_ref(), Some(&state), &mut ending)
        .await;

    let task = report(&ending)?.task.as_ref();
    let task = task.ok_or_else(|| error::config("task report missing"))?;
    assert_eq!(task.disposition, DurableTaskDisposition::Blocked);
    server.stop();
    Ok(())
}

/// A fresh pull request's checkout is proved from its export, then retained
/// as the sandbox holds it: the chunks of its volume, read whole, and no
/// generation the volume's next save could be a delta on.
#[tokio::test]
async fn a_fresh_pull_request_on_a_volume_retains_its_chunks_as_the_base() -> Result<()> {
    let root = tempfile::tempdir()?;
    let repository = root.path().join("widget");
    test_support::repository(&repository);
    let head = test_support::head(&repository, "HEAD");
    let mut fixture = Fixture::new(retained)?;
    pull_request(&mut fixture, &head)?;
    let volume = Arc::new(FakeVolume::default());
    let chunks = [(0, vec![7; 16]), (4, vec![1; 5])];
    *volume
        .chunks
        .lock()
        .map_err(|_poisoned| error::config("volume poisoned"))? = chunks.into();
    let engine = FakeEngine {
        workspace: Some(root.path().to_owned()),
        toolbox: Some(api_toolbox()),
        volume: Some(Arc::clone(&volume)),
        ..FakeEngine::default()
    };
    let sandbox = engine
        .sandbox()
        .await
        .map_err(|source| error::boundary("fixture sandbox", source))?;
    let owner = OnceLock::new();

    fixture
        .run()?
        .prepare_recovery(sandbox.as_ref(), &fixture.build(&owner))
        .await?;

    let state = owner.get();
    let state = state.ok_or_else(|| error::config("recovery owner missing"))?;
    let base = state.base.as_ref();
    let base = base.ok_or_else(|| error::config("the checkout was not retained"))?;
    assert_eq!(base.mode, CheckpointMode::RetainBase);
    let calls = fixture.rig.calls();
    let planned = calls
        .iter()
        .find(|call| call.verb == Verb::DurableTaskCheckpointPlan)
        .and_then(|call| call.body.as_ref())
        .ok_or_else(|| error::config("no base was planned"))?;
    let planned: af_wire::durable_task::CheckpointPlanInput =
        serde_json::from_slice(planned).map_err(error::encode)?;
    assert_eq!(
        (planned.entry_count, planned.logical_bytes),
        (2, 21),
        "the base is the volume's chunks, not the exported files"
    );
    assert_eq!(asked(&volume)?, (vec![None], vec![None]));
    Ok(())
}

/// A base another runner retained in one-mebibyte chunks: the page it
/// answers lists one, and its plan's root is that page's.
fn retained_in_mebibytes(call: &Call) -> Option<Answer> {
    let page = CheckpointPage {
        blocks: vec![CheckpointBlock {
            index: 0,
            size: 16,
            sha256: af_core::etag::sha256_hex(&[7; 16]),
            object: ID.to_owned(),
        }],
        block_bytes: Some(1024 * 1024),
        ..fixture::page()
    };
    let retained = || {
        let digest = af_core::etag::sha256_hex(&serde_json::to_vec(&page).map_err(error::encode)?);
        let root = af_crypto::checkpoint_digest::manifest_root([(PAGE, digest.as_str())]);
        let mut plan = fixture::plan()?;
        plan.mode = CheckpointMode::RetainBase;
        plan.manifest_root = Some(root);
        Ok::<_, crate::Error>(plan)
    };
    match call.verb {
        Verb::DurableTaskCheckpointPlan => Some(match retained() {
            Ok(plan) => test_support::json(&plan),
            Err(failure) => Answer::Fail(failure),
        }),
        Verb::DurableTaskCheckpointAuthorizations => Some(match retained() {
            Ok(plan) => test_support::json(&CheckpointAuthorizations {
                plan,
                objects: vec![],
            }),
            Err(failure) => Answer::Fail(failure),
        }),
        Verb::DurableTaskCheckpointPage => Some(test_support::json(&page)),
        _ => None,
    }
}

/// A base retained elsewhere at another chunk size than this runner cuts
/// volumes into holds the task's volume to its own: the workspace keeps the
/// size it was first saved with, and the base's chunk is what a whole save
/// over it covers.
#[tokio::test]
async fn a_reused_base_holds_the_volume_to_the_chunk_size_it_was_saved_with() -> Result<()> {
    let root = tempfile::tempdir()?;
    let repository = root.path().join("widget");
    test_support::repository(&repository);
    let head = test_support::head(&repository, "HEAD");
    let mut fixture = Fixture::new(retained_in_mebibytes)?;
    pull_request(&mut fixture, &head)?;
    let volume = Arc::new(FakeVolume::default());
    let engine = FakeEngine {
        workspace: Some(root.path().to_owned()),
        toolbox: Some(api_toolbox()),
        volume: Some(Arc::clone(&volume)),
        ..FakeEngine::default()
    };
    let sandbox = engine
        .sandbox()
        .await
        .map_err(|source| error::boundary("fixture sandbox", source))?;
    let owner = OnceLock::new();

    fixture
        .run()?
        .prepare_recovery(sandbox.as_ref(), &fixture.build(&owner))
        .await?;

    let state = owner.get();
    let state = state.ok_or_else(|| error::config("recovery owner missing"))?;
    assert_eq!(state.retained.block_bytes, Some(1024 * 1024));
    assert_eq!(
        state.retained.blocks,
        [RetainedBlock { index: 0, size: 16 }]
    );
    let cut = volume.cut.lock();
    let cut = cut.map_err(|_poisoned| error::config("volume poisoned"))?;
    assert_eq!(
        *cut,
        [1024 * 1024],
        "told once, after its quiesce was released"
    );
    Ok(())
}
