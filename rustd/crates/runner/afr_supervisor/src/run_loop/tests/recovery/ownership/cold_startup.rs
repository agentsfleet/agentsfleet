//! Cold PR startup verifies commit OIDs on host before vsock import, fetches
//! single-branch shallow depth=1, retains the base walk catalog so the first
//! task save walks only edited paths with `parent = None`, and skips
//! `env/renew` only on virgin sandboxes.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use af_chunk_store::MemoryStore;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointCommitInput, CheckpointObject, CheckpointObjectStatus,
    CheckpointObjectsInput, CheckpointObjectsPage, CheckpointPageInput, CheckpointPlanInput,
};
use afr_engine::{FileSnapshots, SnapshotFormat, SnapshotRef, fresh_sandbox_id, restore_workspace};
use bytes::Bytes;
use rustix::time::{ClockId, clock_getres, clock_gettime};

use super::final_capture_tests::{ending, report};
use super::prepare_tests::pull_request;
use super::virgin_probe::VirginProbe;
use super::*;

const BASE_ID: &str = "019f0000-0000-7000-8000-000000000010";
const FIRST_SAVE_ID: &str = "019f0000-0000-7000-8000-000000000011";
const FIRST_PAGE_ID: &str = "019f0000-0000-7000-8000-000000000012";

pub(super) async fn pass_clock_tick() -> Result<()> {
    #[cfg(target_os = "linux")]
    let clock = ClockId::RealtimeCoarse;
    #[cfg(not(target_os = "linux"))]
    let clock = ClockId::Realtime;
    let finished = clock_gettime(ClockId::Realtime);
    let step = Duration::try_from(clock_getres(clock))
        .map_err(|source| error::boundary("clock resolution", source))?;
    while clock_gettime(clock) <= finished {
        tokio::time::sleep(step).await;
    }
    Ok(())
}

fn recording_fixture(seen_plans: Arc<Mutex<Vec<CheckpointPlanInput>>>) -> Result<Fixture> {
    let stored: Arc<Mutex<BTreeMap<String, String>>> = Arc::default();
    Fixture::new(move |call| match call.verb {
        Verb::DurableTaskCheckpointPlan => {
            let input: CheckpointPlanInput = serde_json::from_slice(call.body.as_ref()?).ok()?;
            seen_plans.lock().ok()?.push(input.clone());
            let mut plan = fixture::plan().ok()?;
            plan.mode = input.mode;
            plan.parent = input.parent;
            if input.mode == CheckpointMode::RetainBase {
                plan.base_commit_oid = input.commit_oid;
                plan.checkpoint_id = BASE_ID.to_owned();
            } else {
                plan.page_ids = vec![FIRST_PAGE_ID.to_owned()];
                plan.manifest_root = None;
                plan.checkpoint_id = FIRST_SAVE_ID.to_owned();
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
        Verb::DurableTaskCheckpointObjectsRegister => reply_objects(call.body.as_ref()?, &stored),
        Verb::DurableTaskCheckpointPageWrite => {
            let input: CheckpointPageInput = serde_json::from_slice(call.body.as_ref()?).ok()?;
            Some(test_support::json(&input.contents))
        }
        Verb::DurableTaskCheckpointCommit => reply_commit(call.body.as_ref()?),
        _ => None,
    })
}

fn reply_objects(body: &Bytes, stored: &Arc<Mutex<BTreeMap<String, String>>>) -> Option<Answer> {
    let input: CheckpointObjectsInput = serde_json::from_slice(body).ok()?;
    let mut map = stored.lock().ok()?;
    let items = input
        .objects
        .into_iter()
        .map(|plaintext| {
            let key = format!("{}:{}:{}", plaintext.kind, plaintext.sha256, plaintext.size);
            let next = map.len() + 0x20;
            let id = map
                .entry(key)
                .or_insert_with(|| format!("019f0000-0000-7000-8000-{next:012x}"))
                .clone();
            CheckpointObject {
                object_id: id,
                repository: "api-only".to_owned(),
                plaintext,
                status: CheckpointObjectStatus::Reused,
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

fn reply_commit(body: &Bytes) -> Option<Answer> {
    let input: CheckpointCommitInput = serde_json::from_slice(body).ok()?;
    let mut plan = fixture::plan().ok()?;
    plan.checkpoint_id = FIRST_SAVE_ID.to_owned();
    plan.page_ids = vec![FIRST_PAGE_ID.to_owned()];
    plan.manifest_root = Some(input.manifest_root);
    plan.history_digest = Some(input.history_digest);
    plan.covered_input_sequence = input.covered_input_sequence;
    plan.effect_watermark = input.effect_watermark;
    Some(test_support::json(&plan))
}

#[tokio::test]
async fn test_cold_startup_verifies_oid_keeps_walk_and_skips_virgin_renew() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let seen_plans: Arc<Mutex<Vec<CheckpointPlanInput>>> = Arc::default();
    let mut fixture = recording_fixture(Arc::clone(&seen_plans))?;

    let remote = fixture.rig.origins().join("acme/widget.git");
    test_support::repository(&remote);
    test_support::commit(&remote, "untouched.txt", "keep me intact\n");
    let head = test_support::head(&remote, "HEAD");
    pull_request(&mut fixture, &head)?;

    let (engine, sandbox) = sandbox(workspace.path(), Parking::Works).await?;
    assert_oid_checkout_and_shallow(&fixture, &engine, sandbox.as_ref(), workspace.path(), &head)
        .await?;

    pass_clock_tick().await?;
    let owner = OnceLock::new();
    let run = fixture.run()?;
    run.prepare_recovery(sandbox.as_ref(), &fixture.build(&owner))
        .await?;
    assert_eq!(engine.exports.load(Ordering::SeqCst), 0);
    let state = owner
        .get()
        .ok_or_else(|| error::config("recovery state missing"))?;
    let task_state = state
        .durable_task()
        .ok_or_else(|| error::config("durable task state missing"))?;
    assert!(task_state.base_walk.is_some());

    assert_first_save_walks_only_edited(
        &run,
        &fixture,
        &engine,
        sandbox.as_ref(),
        state,
        workspace.path(),
        &seen_plans,
    )
    .await?;
    assert_virgin_and_reused_renew(sandbox.as_ref()).await?;
    Ok(())
}

async fn assert_oid_checkout_and_shallow(
    fixture: &Fixture,
    engine: &FakeEngine,
    sandbox: &dyn Sandbox,
    workspace: &std::path::Path,
    head: &str,
) -> Result<()> {
    let staged = fixture.rig.lessee.staging.stage(sandbox.id())?;
    let bad = crate::workspace_clone::Request {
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
        expected_head: Some(&"0".repeat(40)),
    };
    let moved = fixture
        .rig
        .lessee
        .mirrors
        .land(bad, &staged, sandbox.agent(), &CancellationToken::new())
        .await;
    assert!(matches!(
        moved.as_ref().map_err(crate::Error::kind),
        Err(error::ErrorKind::Config { detail })
            if *detail == "task branch moved before initial capture"
    ));
    assert_eq!(engine.import_streams_opened.load(Ordering::SeqCst), 0);

    let good = crate::workspace_clone::Request {
        expected_head: Some(head),
        ..bad
    };
    fixture
        .rig
        .lessee
        .mirrors
        .land(good, &staged, sandbox.agent(), &CancellationToken::new())
        .await?;
    assert_eq!(engine.import_streams_opened.load(Ordering::SeqCst), 1);
    assert_eq!(
        test_support::git(&workspace.join("widget"), &["rev-list", "--count", "HEAD"]),
        "1"
    );
    assert_eq!(
        test_support::git(&workspace.join("widget"), &["status", "--porcelain"]),
        ""
    );
    Ok(())
}

async fn assert_first_save_walks_only_edited(
    run: &Run<'_>,
    fixture: &Fixture,
    engine: &FakeEngine,
    sandbox: &dyn Sandbox,
    state: &State,
    workspace: &std::path::Path,
    seen_plans: &Mutex<Vec<CheckpointPlanInput>>,
) -> Result<()> {
    std::fs::write(
        workspace.join("widget/README.md"),
        "edited on cold startup with longer content\n",
    )?;
    let mut ended = ending(fixture)?;
    run.capture_final(sandbox, Some(state), &mut ended).await;
    assert_eq!(
        report(&ended)?
            .task
            .as_ref()
            .and_then(|task| task.checkpoint_id.as_deref()),
        Some(FIRST_SAVE_ID)
    );
    let walked = engine
        .walked
        .lock()
        .map_err(|_poisoned| error::config("walked lock"))?
        .clone();
    let second_walk = walked
        .get(1)
        .ok_or_else(|| error::config("expected second quiesce walk"))?;
    assert_eq!(second_walk.0.as_deref(), Some(BASE_ID));
    let paths: Vec<String> = second_walk
        .1
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert!(paths.iter().any(|p| p == "widget/README.md"), "{paths:?}");
    assert!(
        !paths.iter().any(|p| p == "widget/untouched.txt"),
        "{paths:?}"
    );
    let plans = seen_plans
        .lock()
        .map_err(|_poisoned| error::config("plans lock"))?;
    let first_save = plans
        .iter()
        .find(|p| p.mode == CheckpointMode::Incremental)
        .ok_or_else(|| error::config("incremental save missing"))?;
    assert_eq!(first_save.parent, None);
    Ok(())
}

async fn assert_virgin_and_reused_renew(sandbox: &dyn Sandbox) -> Result<()> {
    let store = Arc::new(MemoryStore::default());
    let spools = tempfile::tempdir()?;
    let chunk_store = Arc::clone(&store) as Arc<dyn af_chunk_store::ChunkStore>;
    let snapshots = FileSnapshots::new(Some(chunk_store), spools.path().to_owned());
    let snap = snapshots
        .take(sandbox, fresh_sandbox_id())
        .await
        .map_err(|source| error::boundary("snapshot take", source))?;
    let snapshot_ref = SnapshotRef::new(
        snap.id().clone(),
        sandbox.environment().clone(),
        snap.generation(),
        SnapshotFormat::Files,
    );
    let virgin_dir = tempfile::tempdir()?;
    let virgin = VirginProbe::new(
        virgin_dir.path().to_owned(),
        sandbox.environment().clone(),
        *sandbox.granted(),
        true,
        spools.path().to_owned(),
        Arc::clone(&store),
    );
    restore_workspace(&virgin, spools.path(), &snapshot_ref, &*store)
        .await
        .map_err(|source| error::boundary("virgin restore", source))?;
    assert_eq!(virgin.renewed.load(Ordering::SeqCst), 0);

    let reused_dir = tempfile::tempdir()?;
    let reused = VirginProbe::new(
        reused_dir.path().to_owned(),
        sandbox.environment().clone(),
        *sandbox.granted(),
        false,
        spools.path().to_owned(),
        store,
    );
    restore_workspace(&reused, spools.path(), &snapshot_ref, &*reused.store)
        .await
        .map_err(|source| error::boundary("reused restore", source))?;
    assert_eq!(reused.renewed.load(Ordering::SeqCst), 1);
    Ok(())
}
