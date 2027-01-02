//! A durable task's save over a ready workspace commits and keeps its tree,
//! so the next save and the run's final capture read only what changed on it;
//! a save answered at its pause reaches the run, a run that ends while its
//! save publishes still waits for the commit, and a save that panics fails
//! the run.

use super::boundary_tests::snapshot;
use super::final_capture_tests::{ending, owner as final_owner, report, serving};
use super::*;
use crate::run_loop::recovery_boundary::{BoundaryOwner, Workspace};
use crate::run_loop::tests::recovery::{CHECKPOINT, server::Server};
use afr_agent::{
    CommittedRecovery, RecoveryBoundarySink as _, RecoverySave, RecoverySkip, RecoverySnapshot,
    RecoveryState,
};

/// A sandbox on the API toolbox serving an empty workspace, whose tenant leaf
/// can be frozen, as a ready file workspace is.
async fn ready(root: &std::path::Path) -> Result<Box<dyn Sandbox>> {
    FakeEngine {
        workspace: Some(root.to_owned()),
        toolbox: Some(api_toolbox()),
        freezes: true,
        ..FakeEngine::default()
    }
    .sandbox()
    .await
    .map_err(|source| error::boundary("fixture sandbox", source))
}

/// `request`, carrying a conversation to save, its task naming `checkpoint`
/// as the task's last save.
fn naming(mut request: RecoverySnapshot, checkpoint: Option<&str>) -> RecoverySnapshot {
    if let RecoveryState::DurableTask(task) = &mut request.state {
        task.task.checkpoint_id = checkpoint.map(|id| id.to_owned().into());
        task.history = Zeroizing::new(b"saved conversation".to_vec());
    }
    request
}

/// The `parent` each checkpoint plan the server was asked for named.
fn parents(server: &Server) -> Result<Vec<serde_json::Value>> {
    let archive = server
        .archive
        .lock()
        .map_err(|_poisoned| error::config("archive poisoned"))?;
    Ok(archive
        .calls
        .iter()
        .filter(|(path, _)| path.ends_with("/checkpoints"))
        .map(|(_, body)| body.get("parent").cloned().unwrap_or_default())
        .collect())
}

fn committed(saved: afr_agent::Result<RecoverySave>) -> Result<String> {
    let Ok(RecoverySave::Committed(receipt)) = saved else {
        return Err(error::config("the save did not commit"));
    };
    match receipt.checkpoint {
        CommittedRecovery::DurableTask { checkpoint_id, .. } => Ok(checkpoint_id),
        CommittedRecovery::Turn(_) => Err(error::config("a task save committed a turn")),
    }
}

#[tokio::test]
async fn a_task_save_over_a_ready_workspace_keeps_its_tree_for_the_next_save_to_build_on()
-> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    let server = serving(&mut fixture).await?;
    let root = tempfile::tempdir()?;
    let cell = OnceLock::from(ready(root.path()).await?);
    let state = OnceLock::new();
    let run = fixture.run()?;
    let (_, mut boundary) = BoundaryOwner::new(
        &run,
        Workspace::Building {
            cell: &cell,
            recovery: &state,
        },
    );

    let first = boundary.capture(naming(snapshot(&fixture)?, None)).await;
    assert_eq!(committed(first)?, CHECKPOINT);
    let kept = boundary
        .lineage
        .as_ref()
        .map(|tree| tree.head().to_string());
    assert_eq!(
        kept.as_deref(),
        Some(CHECKPOINT),
        "the owner holds the tree"
    );
    let second = boundary
        .capture(naming(snapshot(&fixture)?, Some(CHECKPOINT)))
        .await;

    assert_eq!(committed(second)?, CHECKPOINT);
    assert_eq!(
        parents(&server)?,
        [serde_json::Value::Null, serde_json::json!(CHECKPOINT)],
        "the first save wrote the whole tree, the second a delta on it"
    );
    drop(boundary);
    server.stop();
    Ok(())
}

#[tokio::test]
async fn a_final_capture_after_a_save_this_run_made_is_a_delta_on_it() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    let server = serving(&mut fixture).await?;
    let root = tempfile::tempdir()?;
    let cell = OnceLock::from(ready(root.path()).await?);
    let state = OnceLock::new();
    let run = fixture.run()?;
    let (_, mut boundary) = BoundaryOwner::new(
        &run,
        Workspace::Building {
            cell: &cell,
            recovery: &state,
        },
    );
    committed(boundary.capture(naming(snapshot(&fixture)?, None)).await)?;
    let saved = boundary.lineage.take();
    drop(boundary);
    let mut ended = ending(&fixture)?;
    if let Ending::Ran { output, .. } = &mut ended
        && let Some(recovery) = output.recovery.as_mut()
    {
        recovery.task.checkpoint_id = Some(CHECKPOINT.to_owned().into());
    }
    let sandbox = cell
        .get()
        .ok_or_else(|| error::config("fixture sandbox missing"))?;

    run.capture_final(
        sandbox.as_ref(),
        Some(&final_owner().ended_on(saved)),
        &mut ended,
    )
    .await;

    let task = report(&ended)?.task.as_ref();
    assert_eq!(
        task.and_then(|task| task.checkpoint_id.as_deref()),
        Some(CHECKPOINT)
    );
    assert_eq!(
        parents(&server)?,
        [serde_json::Value::Null, serde_json::json!(CHECKPOINT)],
        "the final capture is a delta on the save the run made"
    );
    server.stop();
    Ok(())
}

#[tokio::test]
async fn a_save_answered_at_its_pause_reaches_the_run_while_the_owner_serves_on() -> Result<()> {
    let fixture = Fixture::new(|_| None)?;
    let run = fixture.run()?;
    let (cell, state) = (OnceLock::new(), OnceLock::new());
    let (sink, boundary) = BoundaryOwner::new(
        &run,
        Workspace::Building {
            cell: &cell,
            recovery: &state,
        },
    );
    let request = snapshot(&fixture)?;
    let mut answered = None;

    let (ending, kept) = boundary
        .beside(async {
            answered = Some(sink.save(request).await);
            crate::run_loop::failed(af_wire::report::FailureClass::RunnerCrash, "the run ended")
        })
        .await;

    assert!(matches!(
        answered,
        Some(Ok(RecoverySave::Skipped(RecoverySkip::WorkspaceBuilding)))
    ));
    assert!(
        matches!(ending, Ending::Failed { .. }),
        "the run's own ending"
    );
    assert!(kept.is_none(), "nothing was saved");
    Ok(())
}

#[tokio::test]
async fn a_run_that_ends_while_its_save_publishes_still_waits_for_the_commit() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    let server = serving(&mut fixture).await?;
    let run = fixture.run()?;
    let (sink, boundary) = BoundaryOwner::new(&run, Workspace::ApiOnly);
    let request = naming(snapshot(&fixture)?, Some(ID));
    let capture = af_core::test_util::trace::Capture::install();
    let mut published = None;

    let (ending, kept) = boundary
        .beside(async {
            published = Some(sink.save(request).await);
            crate::run_loop::failed(af_wire::report::FailureClass::RunnerCrash, "the run ended")
        })
        .await;

    let Some(Ok(RecoverySave::Publishing(publication))) = published else {
        return Err(error::config("the save did not publish beside the run"));
    };
    assert!(
        matches!(ending, Ending::Failed { .. }),
        "the run's own ending"
    );
    assert_eq!(committed(publication.settled().await)?, CHECKPOINT);
    let joined = capture.only("checkpoint_publication_joined");
    assert!(joined.field("wait_ms").is_some());
    assert_eq!(joined.field("run_id"), Some(run.ids.run.as_str()));
    let upload = capture.only("checkpoint_upload_measured");
    assert_eq!(upload.field("run_id"), joined.field("run_id"));
    let saved = capture.only("checkpoint_published");
    assert_eq!(saved.field("run_id"), joined.field("run_id"));
    assert!(kept.is_some(), "the owner hands back the tree it committed");
    server.stop();
    Ok(())
}

/// A panic in the engine's guest agent, before the pause or after the commit,
/// fails the save and stops the run, never the owner.
#[tokio::test]
async fn a_capture_that_panics_stops_the_run_and_fails_the_save() -> Result<()> {
    for parking in [Parking::AgentPanics, Parking::ReleasePanics] {
        let mut fixture = Fixture::new(|_| None)?;
        let server = serving(&mut fixture).await?;
        let root = tempfile::tempdir()?;
        let engine = FakeEngine {
            workspace: Some(root.path().to_owned()),
            toolbox: Some(api_toolbox()),
            freezes: true,
            parking,
            ..FakeEngine::default()
        };
        let cell = OnceLock::from(
            engine
                .sandbox()
                .await
                .map_err(|source| error::boundary("fixture sandbox", source))?,
        );
        let state = OnceLock::new();
        let run = fixture.run()?;
        let (_, mut boundary) = BoundaryOwner::new(
            &run,
            Workspace::Building {
                cell: &cell,
                recovery: &state,
            },
        );

        let saved = boundary.capture(naming(snapshot(&fixture)?, None)).await;

        assert!(
            saved.is_err_and(
                |failure| failure.code() == af_core::error_code::INTERNAL_OPERATION_FAILED
            ),
            "{parking:?}"
        );
        assert!(run.interrupt.is_cancelled(), "{parking:?}");
        server.stop();
    }
    Ok(())
}
