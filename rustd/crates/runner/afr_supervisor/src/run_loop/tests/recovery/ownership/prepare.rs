//! Preparing a durable task's recovery: a fresh task restores nothing, a
//! durable workspace without a native task never parks, and a fresh pull
//! request retains its checkout as the base unless that checkout moved.

use super::*;

#[tokio::test]
async fn a_fresh_api_durable_task_takes_no_file_permit_and_restores_nothing() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    let task = fixture
        .prepared
        .inputs
        .current_durable_task
        .as_mut()
        .ok_or_else(|| error::config("fixture task missing"))?;
    task.checkpoint_id = None;
    task.checkpoint_generation = None;
    let root = tempfile::tempdir()?;
    let (engine, sandbox) = sandbox(root.path(), Parking::Works).await?;
    let owner = OnceLock::new();
    let run = fixture.run()?;
    let build = fixture.build(&owner);

    run.prepare_recovery(sandbox.as_ref(), &build).await?;

    let state = owner
        .get()
        .and_then(State::durable_task)
        .ok_or_else(|| error::config("recovery owner missing"))?;
    assert!(state.history.is_none());
    assert!(state.base.is_none());
    assert_eq!(state.base_paths, Vec::<String>::new());
    assert_eq!(
        engine.parked.load(Ordering::SeqCst),
        0,
        "a restore parks nothing"
    );
    let again = run.prepare_recovery(sandbox.as_ref(), &build).await;
    assert!(matches!(
        again.as_ref().map_err(crate::Error::kind),
        Err(error::ErrorKind::Config { detail }) if *detail == "sandbox recovery was prepared twice"
    ));
    drop(run);
    assert_eq!(fixture.rig.calls().len(), 0, "a fresh task reads nothing");
    Ok(())
}

#[tokio::test]
async fn a_durable_workspace_without_a_native_durable_task_never_parks() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    fixture.prepared.inputs.current_durable_task = None;
    let root = tempfile::tempdir()?;
    let (engine, sandbox) = sandbox(root.path(), Parking::Works).await?;
    let owner = OnceLock::new();

    let result = fixture
        .run()?
        .prepare_recovery(sandbox.as_ref(), &fixture.build(&owner))
        .await;

    assert!(matches!(
        result.as_ref().map_err(crate::Error::kind),
        Err(error::ErrorKind::Config { detail }) if *detail == "durable workspace has no native task"
    ));
    assert!(owner.get().is_none());
    assert_eq!(engine.parked.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.rig.calls().len(), 0);
    Ok(())
}

/// A native owner whose plan retains an already committed base of one empty
/// page, the shape a fresh pull-request checkout's first capture answers.
fn retained(call: &Call) -> Option<Answer> {
    let retained = || {
        let mut plan = fixture::plan()?;
        plan.mode = CheckpointMode::RetainBase;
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
        Verb::DurableTaskCheckpointPage => Some(test_support::json(&fixture::page())),
        _ => None,
    }
}

/// The fixture's task, now a fresh pull request whose checkout heads at `head`.
pub(super) fn pull_request(fixture: &mut Fixture, head: &str) -> Result<()> {
    let task = fixture
        .prepared
        .inputs
        .current_durable_task
        .as_mut()
        .ok_or_else(|| error::config("fixture task missing"))?;
    task.checkpoint_id = None;
    task.checkpoint_generation = None;
    task.target = DurableTaskTarget::ExistingPr {
        repository: "acme/widget".to_owned(),
        repository_id: 42,
        number: 3,
        branch: "repair".to_owned(),
        base: "main".to_owned(),
        head: head.to_owned(),
        tree: "b".repeat(40),
        url: "https://github.com/acme/widget/pull/3".to_owned(),
    };
    Ok(())
}

#[tokio::test]
async fn a_fresh_pull_request_retains_its_checkout_as_the_base_before_the_model_runs() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let repository = root.path().join("widget");
    test_support::repository(&repository);
    let head = test_support::head(&repository, "HEAD");
    let mut fixture = Fixture::new(retained)?;
    pull_request(&mut fixture, &head)?;
    let (engine, sandbox) = sandbox(root.path(), Parking::Works).await?;
    let owner = OnceLock::new();

    fixture
        .run()?
        .prepare_recovery(sandbox.as_ref(), &fixture.build(&owner))
        .await?;

    let state = owner
        .get()
        .and_then(State::durable_task)
        .ok_or_else(|| error::config("recovery owner missing"))?;
    assert!(state.history.is_none(), "a fresh task has no history");
    let base = state
        .base
        .as_ref()
        .ok_or_else(|| error::config("the checkout was not retained"))?;
    assert_eq!(base.checkpoint_id, ID);
    assert_eq!(base.mode, CheckpointMode::RetainBase);
    assert!(state.base_paths.is_empty(), "the retained page is empty");
    assert_eq!(
        engine.parked.load(Ordering::SeqCst),
        0,
        "a restore parks nothing"
    );
    let calls = fixture.rig.calls();
    let planned = calls
        .iter()
        .find(|call| call.verb == Verb::DurableTaskCheckpointPlan)
        .and_then(|call| call.body.as_ref())
        .ok_or_else(|| error::config("no base was planned"))?;
    let planned: af_wire::durable_task::CheckpointPlanInput =
        serde_json::from_slice(planned).map_err(error::encode)?;
    assert_eq!(planned.mode, CheckpointMode::RetainBase);
    assert_eq!(planned.commit_oid.as_deref(), Some(head.as_str()));
    assert_eq!(
        engine.exports.load(Ordering::SeqCst),
        0,
        "cold PR startup verifies OID on host with zero guest exports"
    );
    assert!(
        state.base_walk.is_some(),
        "cold PR startup retains the base walk catalog keyed by base_commit_oid"
    );
    assert!(
        calls
            .iter()
            .any(|call| call.verb == Verb::DurableTaskCheckpointAuthorizations),
        "the retained base was inspected"
    );
    Ok(())
}

#[tokio::test]
async fn a_pull_request_checkout_that_moved_is_refused_before_any_import() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut fixture = Fixture::new(retained)?;
    let remote = fixture.rig.origins().join("acme/widget.git");
    test_support::repository(&remote);
    let (engine, sandbox) = sandbox(root.path(), Parking::Works).await?;
    let staged = fixture.rig.lessee.staging.stage(sandbox.id())?;
    let request = crate::workspace_clone::Request {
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
        expected_head: Some(&"c".repeat(40)),
    };

    let result = fixture
        .rig
        .lessee
        .mirrors
        .land(request, &staged, sandbox.agent(), &CancellationToken::new())
        .await;

    assert!(matches!(
        result.as_ref().map_err(crate::Error::kind),
        Err(error::ErrorKind::Config { detail }) if *detail == "task branch moved before initial capture"
    ));
    assert_eq!(
        engine.import_streams_opened.load(Ordering::SeqCst),
        0,
        "a moved branch aborts on host before streaming anything to the guest"
    );
    assert_eq!(engine.exports.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.rig.calls().len(), 0, "nothing was planned");
    Ok(())
}

/// When the saved checkpoint's commit differs from the task's live head,
/// recovery verifies the fresh checkout, retains a fresh base at the new head,
/// restores only the conversation history (skipping saved files), and marks the
/// moved head commit for the agent prompt (`M265_001` §8).
#[tokio::test]
async fn a_moved_pull_request_head_restores_conversation_only_over_fresh_checkout() -> Result<()> {
    let root = tempfile::tempdir()?;
    let repository = root.path().join("widget");
    test_support::repository(&repository);
    let live_head = test_support::head(&repository, "HEAD");
    let old_head = "1".repeat(40);
    assert_ne!(live_head, old_head);

    let auth_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let auth_counter = Arc::clone(&auth_count);
    let mut fixture = Fixture::new(move |call| match call.verb {
        Verb::DurableTaskCheckpointPlan => {
            let mut plan = fixture::plan().ok()?;
            plan.mode = CheckpointMode::RetainBase;
            Some(test_support::json(&plan))
        }
        Verb::DurableTaskCheckpointAuthorizations => {
            let n = auth_counter.fetch_add(1, Ordering::SeqCst);
            let mut plan = fixture::plan().ok()?;
            plan.mode = if n == 0 {
                CheckpointMode::RetainBase
            } else {
                CheckpointMode::Incremental
            };
            Some(test_support::json(&CheckpointAuthorizations {
                plan,
                objects: vec![],
            }))
        }
        Verb::DurableTaskCheckpointPage => Some(test_support::json(&fixture::page())),
        Verb::DurableTaskCheckpointPin => Some(test_support::json(&fixture::plan().ok()?.pin)),
        _ => None,
    })?;
    pull_request(&mut fixture, &live_head)?;
    let task = fixture
        .prepared
        .inputs
        .current_durable_task
        .as_mut()
        .ok_or_else(|| error::config("fixture task missing"))?;
    task.checkpoint_id = Some(ID.into());
    task.checkpoint_generation = Some(1);
    task.checkpoint_commit_oid = Some(old_head.into());
    assert_eq!(task.moved_head(), Some(live_head.as_str()));

    let (_, sandbox) = sandbox(root.path(), Parking::Works).await?;
    let owner = OnceLock::new();
    fixture
        .run()?
        .prepare_recovery(sandbox.as_ref(), &fixture.build(&owner))
        .await?;

    let state = owner
        .get()
        .and_then(State::durable_task)
        .ok_or_else(|| error::config("recovery owner missing"))?;
    let history = state
        .history
        .as_ref()
        .ok_or_else(|| error::config("conversation history must be restored"))?;
    assert_eq!(history.moved_head.as_deref(), Some(live_head.as_str()));
    let base = state
        .base
        .as_ref()
        .ok_or_else(|| error::config("fresh base must be retained at live head"))?;
    assert_eq!(base.mode, CheckpointMode::RetainBase);
    // Verify only base inspection + history-only restore authorizations ran (no file object downloads).
    let calls = fixture.rig.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.verb == Verb::DurableTaskCheckpointAuthorizations)
            .count(),
        2,
        "history-only restore must authorize only base inspection and checkpoint header"
    );
    Ok(())
}
