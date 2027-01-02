//! A turn save holds the run only for its quiesce: every daemon call follows the
//! resume, a publication that fails or dies keeps the previous generation, and
//! the quiesce's staging file goes with it.

use self::fixture::{
    Log, Recording, owner, quiesce_files, quiesced, recorded_plane, sandbox, save, save_against,
};
use super::capture_tests::{Checked, Fault, Remote, snapshot, workspace};
use super::{Encrypted, ID, captured, scope};
use crate::recovery::NativeTurn;
use crate::recovery::transfer::http_tests::server::Server;
use crate::run_loop::quiesce::{QuiesceSource, release};
use crate::staging::Staging;
use af_core::{id::Uuid7, test_util::trace::Capture};
use afr_engine::Sandbox;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[path = "pause_fixture.rs"]
mod fixture;

#[tokio::test]
async fn a_save_resumes_before_it_registers_or_uploads() -> Checked {
    let Encrypted { objects, payloads } = captured()?;
    let mut server = Server::simultaneous(payloads).await?;
    let (root, staged) = (workspace()?, tempfile::tempdir()?);
    let (sandbox, steps) = sandbox(root.path()).await?;
    let (log, stop) = (Log::default(), CancellationToken::new());
    let staging = Staging::new(staged.path().to_owned());
    let volume = Recording::over(sandbox.as_ref(), &staging, steps, &log);
    let remote = Arc::new(Mutex::new(Remote::new(objects, &server.url, None)?));
    let (plane, _calls) = recorded_plane(remote, log.clone());
    let (run, transfers) = (Uuid7::parse(ID)?, server.transfers());
    let mut native = NativeTurn::new(&plane, &run, 1, &transfers);

    save(&mut native, sandbox.as_ref(), &volume, &stop).await??;

    let steps = log.steps();
    assert_eq!(
        steps,
        [
            "quiesce", "pause", "walk", "resume", "begin", "register", "seal", "pages", "commit",
            "release"
        ]
    );
    assert_eq!(
        server.seen.try_recv()?.method,
        http::Method::PUT,
        "the workspace's one bundle"
    );
    assert_eq!(
        quiesce_files(staged.path())?,
        0,
        "the quiesce's file went with it"
    );
    server.finish().await
}

/// A pin about to lapse is renewed as the save works, and every renewal is a
/// daemon call, so none runs while the run waits under the pause.
#[tokio::test]
async fn a_pin_about_to_lapse_is_renewed_only_after_the_resume() -> Checked {
    let Encrypted { objects, payloads } = captured()?;
    let mut server = Server::simultaneous(payloads).await?;
    let (root, staged) = (workspace()?, tempfile::tempdir()?);
    let (sandbox, steps) = sandbox(root.path()).await?;
    let (log, stop) = (Log::default(), CancellationToken::new());
    let staging = Staging::new(staged.path().to_owned());
    let volume = Recording::over(sandbox.as_ref(), &staging, steps, &log);
    let remote = Arc::new(Mutex::new(
        Remote::new(objects, &server.url, None)?.lapsing(),
    ));
    let (plane, _calls) = recorded_plane(remote, log.clone());
    let (run, transfers) = (Uuid7::parse(ID)?, server.transfers());
    let mut native = NativeTurn::new(&plane, &run, 1, &transfers);

    save(&mut native, sandbox.as_ref(), &volume, &stop).await??;

    let steps = log.steps();
    let resumed = steps
        .iter()
        .position(|step| *step == "resume")
        .ok_or("the save never resumed")?;
    let renewals: Vec<_> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| **step == "renew")
        .map(|(at, _)| at)
        .collect();
    assert!(!renewals.is_empty(), "{steps:?}");
    assert!(renewals.iter().all(|at| *at > resumed), "{steps:?}");
    assert_eq!(
        server.seen.try_recv()?.method,
        http::Method::PUT,
        "the workspace's one bundle"
    );
    server.finish().await
}

#[tokio::test]
async fn a_publication_failing_after_resume_keeps_the_previous_generation() -> Checked {
    let Encrypted { objects, payloads } = captured()?;
    // The second save's PUT is refused: each save uploads one bundle.
    let server = Server::refusing(payloads, Some(2)).await?;
    let (root, staged) = (workspace()?, tempfile::tempdir()?);
    let (sandbox, steps) = sandbox(root.path()).await?;
    let (log, stop) = (Log::default(), CancellationToken::new());
    let staging = Staging::new(staged.path().to_owned());
    let volume = Recording::over(sandbox.as_ref(), &staging, steps, &log);
    let remote = Arc::new(Mutex::new(Remote::new(objects, &server.url, None)?));
    let (plane, _calls) = recorded_plane(Arc::clone(&remote), log.clone());
    let (run, transfers) = (Uuid7::parse(ID)?, server.transfers());
    let mut native = NativeTurn::new(&plane, &run, 1, &transfers);
    let previous = save(&mut native, sandbox.as_ref(), &volume, &stop).await??;
    // Every object is new to the owner again, and the next save reads the
    // whole workspace, so it uploads the bundle again.
    owner(&remote)?.uploaded = false;
    let logs = Capture::install();

    let failed = save_against(&mut native, sandbox.as_ref(), &volume, None, &stop).await?;

    let failure = failed
        .err()
        .ok_or("a save whose PUT was refused committed")?;
    assert_eq!(
        failure.code(),
        af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE
    );
    let head = owner(&remote)?.head.clone();
    assert_eq!(
        head.as_ref(),
        Some(&previous),
        "the head names the previous generation"
    );
    assert_eq!(
        native.parent().map(ToString::to_string),
        Some(previous.checkpoint_id.0.clone()),
        "the next quiesce reads against it"
    );
    assert_eq!(
        quiesce_files(staged.path())?,
        0,
        "the failed quiesce's file is gone"
    );
    assert!(log.steps().ends_with(&["release uncommitted"]));
    let failed = logs.only("checkpoint_publication_failed");
    assert_eq!(failed.field("owner_kind"), Some("turn"));
    assert_eq!(failed.field("run_id"), Some(run.as_str()));
    assert!(failed.field("publish_ms").is_some());
    Ok(())
}

/// While a commit whose reply was lost is pending, the next quiesce reads
/// the whole workspace: the save reconciles that commit first, which moves
/// the head past the tree held, so a delta on the old head would name a
/// parent the owner refuses.
#[tokio::test]
async fn a_save_after_a_lost_commit_reply_reads_the_whole_workspace() -> Checked {
    let Encrypted { objects, payloads } = captured()?;
    let server = Server::simultaneous(payloads).await?;
    let (root, staged) = (workspace()?, tempfile::tempdir()?);
    let (sandbox, steps) = sandbox(root.path()).await?;
    let (log, stop) = (Log::default(), CancellationToken::new());
    let staging = Staging::new(staged.path().to_owned());
    let volume = Recording::over(sandbox.as_ref(), &staging, steps, &log);
    let remote = Arc::new(Mutex::new(Remote::new(objects, &server.url, None)?));
    let (plane, _calls) = recorded_plane(Arc::clone(&remote), log.clone());
    let (run, transfers) = (Uuid7::parse(ID)?, server.transfers());
    let mut native = NativeTurn::new(&plane, &run, 1, &transfers);
    let first = save(&mut native, sandbox.as_ref(), &volume, &stop).await??;
    owner(&remote)?.fault = Some(Fault::LostCommitReply);
    // Optional, so the lost reply is not retried within this save.
    let parent = native.parent().cloned();
    let quiesce = quiesced(sandbox.as_ref(), &volume, parent.as_ref()).await?;
    let source = QuiesceSource(&*quiesce);
    let lost = native
        .capture(snapshot(scope()), Some(&source), &stop, true)
        .await;
    release(quiesce, None).await;
    let pending_parent = native.parent().cloned();
    owner(&remote)?.fault = None;

    let next = save(&mut native, sandbox.as_ref(), &volume, &stop).await?;

    assert!(lost.is_err_and(|failure| failure.is_retryable()));
    assert_eq!(pending_parent, None, "no delta while a commit is pending");
    let next = next?;
    assert_eq!(next.generation, 3, "the pending commit, then this one");
    assert_eq!(first.generation, 1);
    assert_eq!(owner(&remote)?.head.as_ref(), Some(&next));
    assert_eq!(
        native.parent().map(ToString::to_string),
        Some(next.checkpoint_id.0),
        "the next quiesce reads against the new head"
    );
    Ok(())
}

#[tokio::test]
async fn a_runner_killed_between_resume_and_commit_keeps_the_previous_generation() -> Checked {
    let Encrypted {
        objects,
        mut payloads,
    } = captured()?;
    let first = payloads.clone();
    // One more than the save sends: the second save's PUTs wait at the
    // fixture's barrier until the runner is killed under them.
    payloads.insert("/never-sent".to_owned(), Vec::new());
    let committed = Server::simultaneous(first).await?;
    let holding = Server::simultaneous(payloads).await?;
    let (root, staged) = (workspace()?, tempfile::tempdir()?);
    let (sandbox, steps) = sandbox(root.path()).await?;
    let (log, stop) = (Log::default(), CancellationToken::new());
    let staging = Staging::new(staged.path().to_owned());
    let volume = Recording::over(sandbox.as_ref(), &staging, steps, &log);
    let remote = Arc::new(Mutex::new(Remote::new(
        objects.clone(),
        &committed.url,
        None,
    )?));
    let (plane, _calls) = recorded_plane(Arc::clone(&remote), log.clone());
    let run = Uuid7::parse(ID)?;
    let transfers = committed.transfers();
    let mut native = NativeTurn::new(&plane, &run, 1, &transfers);
    let previous = save(&mut native, sandbox.as_ref(), &volume, &stop).await??;
    *owner(&remote)? = Remote::new(objects, &holding.url, None)?;
    owner(&remote)?.head = Some(previous.clone());

    killed_mid_publication(&mut native, sandbox.as_ref(), &volume, &log, &stop).await?;

    let head = owner(&remote)?.head.clone();
    assert_eq!(
        head,
        Some(previous),
        "the head names the previous generation"
    );
    assert_eq!(
        quiesce_files(staged.path())?,
        1,
        "the dead runner left its quiesce's file"
    );
    Staging::sweep(staged.path())?;
    assert_eq!(
        std::fs::read_dir(staged.path())?.count(),
        0,
        "the next boot leaves no staging file"
    );
    Ok(())
}

/// Starts a save and kills it once its uploads are authorized: the
/// publication is dropped mid-flight and its quiesce is never released, as a
/// `SIGKILL` leaves both.
async fn killed_mid_publication(
    native: &mut NativeTurn<'_>,
    sandbox: &dyn Sandbox,
    volume: &Recording<'_>,
    log: &Log,
    stop: &CancellationToken,
) -> Checked {
    let quiesce = quiesced(sandbox, volume, None).await?;
    {
        let source = QuiesceSource(&*quiesce);
        let publication = native.capture(snapshot(scope()), Some(&source), stop, false);
        tokio::pin!(publication);
        while !log.steps().contains(&"seal") {
            tokio::select! {
                biased;
                _published = &mut publication => return Err("the save ended before the kill".into()),
                () = tokio::time::sleep(Duration::from_millis(1)) => {}
            }
        }
    }
    // A killed process runs no destructor: its quiesce's file stays on disk.
    let _killed = std::mem::ManuallyDrop::new(quiesce);
    Ok(())
}
