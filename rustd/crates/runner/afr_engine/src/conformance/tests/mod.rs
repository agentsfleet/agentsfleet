//! The suite judged over fakes: a faithful engine passes every trial, on any
//! root, and each false claim fails the one trial that holds it, by name.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_chunk_store::MemoryStore;
use afr_guest_client::{Events, Feed, GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use libtest_mimic::Failed;

use self::fake::{FAR, Fake, Flaw, Landed, toolbox};
use super::{Context, TRIALS, run_within, shell};
use crate::engine::Root;

mod fake;

/// The trials each flaw must fail.
const PAUSED: &str = "test_a_paused_sandbox_resumes_with_its_files_and_processes";
const MATRIX: &str = "test_the_verdict_matrix_refuses_every_unlisted_destination";
const SAVED_FILES: &str = "test_a_restored_snapshot_holds_the_saved_files";
const NO_PROCESS: &str = "test_no_process_survives_a_restore";
const QUIESCED: &str = "test_a_publication_saves_the_workspace_as_quiesced";
const CROSSES: &str = "test_a_snapshot_crosses_builds_never_roots";
const OLDER_PLAN: &str = "test_a_restore_never_brings_back_an_older_plan";
const GRANT: &str = "test_a_sandbox_enforces_what_its_engine_granted";
const KILL: &str = "test_a_kill_leaves_no_tenant_process";
const STOPPED: &str = "test_a_stopped_sandbox_resumes_on_its_disk_alone";

/// Every trial `fake` fails, by name, with why. Every trial runs to a
/// verdict: a trial passes or fails, and has no third outcome.
#[expect(
    clippy::future_not_send,
    reason = "a trial runs on its caller's thread, as the lane runs it"
)]
async fn failures(fake: &Fake) -> Vec<(&'static str, String)> {
    let store = Arc::new(MemoryStore::default());
    let context = Context {
        far: FAR,
        checkout: &Landed,
        store: &store,
    };
    let mut failed = Vec::new();
    for trial in TRIALS {
        if let Err(why) = trial.run(fake, &context).await {
            failed.push((trial.name(), why.message().unwrap_or_default().to_owned()));
        }
    }
    failed
}

/// The names in `failed`.
fn names(failed: &[(&'static str, String)]) -> Vec<&'static str> {
    failed.iter().map(|(name, _why)| *name).collect()
}

/// A faithful engine passes on our toolbox and on the host's root alike; a
/// claimed `Pause` that answers `Unsupported` fails the pause trial alone,
/// saying so; a metadata address that answers fails the verdict matrix alone.
#[tokio::test]
async fn test_a_false_capability_fails_the_suite() {
    for root in [toolbox(), Root::Host] {
        let failed = failures(&Fake::faithful(root.clone())).await;
        assert_eq!(names(&failed), Vec::<&str>::new(), "{root:?}: {failed:?}");
    }

    let false_pause = failures(&Fake::flawed(Flaw::PauseUnsupported)).await;
    assert_eq!(names(&false_pause), [PAUSED], "{false_pause:?}");
    assert!(
        false_pause
            .iter()
            .all(|(_name, why)| why.contains("cannot park")),
        "{false_pause:?}"
    );

    let leaky = failures(&Fake::flawed(Flaw::MetadataAnswers)).await;
    assert_eq!(names(&leaky), [MATRIX], "{leaky:?}");
}

/// An engine that saves, restores, ends the old environment and returns equal
/// files passes every snapshot trial; one leaving an old process alive, or
/// one byte off, fails the trial that holds it, by name.
#[tokio::test]
async fn test_the_snapshot_trials_hold_every_engine_to_one_behaviour() {
    let cases = [
        (Flaw::Faithful, Vec::<&str>::new()),
        (Flaw::RestoreKeepsAProcess, vec![NO_PROCESS]),
        (Flaw::RestoreChangesAByte, vec![SAVED_FILES, QUIESCED]),
    ];
    for (flaw, expected) in cases {
        let failed = failures(&Fake::snapshotting(flaw)).await;
        assert_eq!(names(&failed), expected, "{flaw:?}: {failed:?}");
    }

    let every: Vec<&str> = TRIALS
        .iter()
        .map(super::Trial::name)
        .filter(|name| {
            ["snapshot", "restore", "quiesce"]
                .iter()
                .any(|kind| name.contains(kind))
        })
        .collect();
    let missing = failures(&Fake::snapshotting(Flaw::SnapshotsNotOffered)).await;
    assert_eq!(names(&missing), every, "{missing:?}");
    let undeclared = failures(&Fake::flawed(Flaw::SnapshotsNotDeclared)).await;
    assert_eq!(names(&undeclared), every, "{undeclared:?}");
    assert_eq!(every.len(), 7);
}

/// A snapshot crosses builds and never roots: a faithful engine refuses a ref
/// naming the host's root, naming `environment`, before anything is read, and
/// restores one naming another toolbox and guest agent build. An engine that
/// restores across roots, or refuses another build, fails this trial alone,
/// by name.
#[tokio::test]
async fn test_a_snapshot_crosses_builds_never_roots() {
    let faithful = failures(&Fake::snapshotting(Flaw::Faithful)).await;
    assert_eq!(names(&faithful), Vec::<&str>::new(), "{faithful:?}");

    let crossing = failures(&Fake::snapshotting(Flaw::RestoreCrossesRoots)).await;
    assert_eq!(names(&crossing), [CROSSES], "{crossing:?}");
    assert!(
        crossing
            .iter()
            .all(|(_name, why)| why.contains("environment")),
        "{crossing:?}"
    );

    let strict = failures(&Fake::snapshotting(Flaw::RestoreRefusesAnotherBuild)).await;
    assert_eq!(names(&strict), [CROSSES], "{strict:?}");
    assert!(
        strict
            .iter()
            .all(|(_name, why)| why.contains("another toolbox and guest agent build")),
        "{strict:?}"
    );
}

/// A restore never brings back an older plan: a snapshot taken under plan 3
/// and restored while 4 is in force leaves 4 in force; a fake whose restore
/// brings back 3 fails this trial alone, by name.
#[tokio::test]
async fn test_a_restore_never_brings_back_an_older_plan() {
    let rolled_back = failures(&Fake::snapshotting(Flaw::RestoreBringsBackThePlan)).await;
    assert_eq!(names(&rolled_back), [OLDER_PLAN], "{rolled_back:?}");
    assert!(
        rolled_back
            .iter()
            .all(|(_name, why)| why.contains("plan 4")),
        "{rolled_back:?}"
    );
}

/// Why `failed` says `name` failed.
fn why<'a>(failed: &'a [(&'static str, String)], name: &str) -> &'a str {
    failed
        .iter()
        .find(|(failing, _why)| *failing == name)
        .map_or("", |(_name, why)| why.as_str())
}

/// An engine with no memory cap that refuses the grant as its capabilities
/// say it must passes the grant trial; one granting less than it was asked,
/// or refusing what its capabilities say it grants, fails that trial, by
/// name, saying which.
#[tokio::test]
async fn test_the_grant_trial_holds_an_engine_to_the_grant_it_states() {
    let stated = failures(&Fake::flawed(Flaw::NothingEnforced)).await;
    assert!(!names(&stated).contains(&GRANT), "{stated:?}");

    let less = failures(&Fake::flawed(Flaw::GrantsLess)).await;
    assert_eq!(names(&less), [GRANT], "{less:?}");
    assert!(
        why(&less, GRANT).starts_with("the grant is the ask"),
        "{less:?}"
    );

    let refusing = failures(&Fake::flawed(Flaw::RefusesWhatItStates)).await;
    assert!(names(&refusing).contains(&GRANT), "{refusing:?}");
    assert!(
        why(&refusing, GRANT).starts_with("a refusal is the one its capabilities state (None)"),
        "{refusing:?}"
    );
}

/// A kill that cannot prove the process tree empty fails the kill trial
/// alone; an engine whose background process never starts fails each trial
/// that needs one; one that parks in a mode it does not declare fails the
/// trial for that mode.
#[tokio::test]
async fn test_the_lifecycle_trials_hold_an_engine_to_what_it_declares() {
    let unproven = failures(&Fake::flawed(Flaw::KillUnproven)).await;
    assert_eq!(names(&unproven), [KILL], "{unproven:?}");
    assert!(
        why(&unproven, KILL).starts_with("the kill proves the tree empty"),
        "{unproven:?}"
    );

    let silent = failures(&Fake::flawed(Flaw::BackgroundWontStart)).await;
    assert_eq!(names(&silent), [KILL, PAUSED, STOPPED], "{silent:?}");

    let undeclared = failures(&Fake::flawed(Flaw::ParksWhatItDoesNotDeclare)).await;
    assert_eq!(names(&undeclared), [STOPPED], "{undeclared:?}");
    assert!(
        why(&undeclared, STOPPED).ends_with("which it does not declare"),
        "{undeclared:?}"
    );
}

/// A trial is named as itself in a debug print, and the context it runs under
/// as the far host it dials alone.
#[test]
fn test_a_trial_and_its_context_debug_as_what_they_name() {
    let store = Arc::new(MemoryStore::default());
    let context = Context {
        far: FAR,
        checkout: &Landed,
        store: &store,
    };

    assert_eq!(
        TRIALS.first().map(|trial| format!("{trial:?}")).as_deref(),
        Some(GRANT)
    );
    assert_eq!(
        format!("{context:?}"),
        "Context { far: FarHost { name: \"far.test\", listed: 10.70.0.2, \
         unlisted: 10.70.0.3, port: 8443, greeting: \"far\" }, .. }"
    );
}

/// A guest agent whose one process never says it ended, or ends without
/// having said how.
#[derive(Debug)]
struct Unfinished {
    hangs: bool,
    held: Mutex<Vec<Feed>>,
}

#[async_trait::async_trait]
impl GuestAgent for Unfinished {
    async fn spawn(&self, _spawn: &Spawn) -> af_guest_wire::Result<Process> {
        let (feed, events) = Events::channel();
        if self.hangs {
            self.held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(feed);
        }
        Ok(Process {
            id: ProcessId::new(1),
            events,
        })
    }

    async fn write(&self, _process: ProcessId, _data: Bytes) -> af_guest_wire::Result<()> {
        Ok(())
    }

    async fn kill(&self, _process: ProcessId) -> af_guest_wire::Result<()> {
        Ok(())
    }
}

/// A command still running at its deadline is called hung, and one whose
/// process vanished without an ending is told so: each is a trial's failure
/// with its own sentence.
#[tokio::test(start_paused = true)]
async fn test_a_command_that_hangs_or_ends_unsaid_fails_with_its_own_sentence() {
    let sentences = [
        (true, "the command hung"),
        (false, "the process ended without saying how"),
    ];
    for (hangs, sentence) in sentences {
        let agent = Unfinished {
            hangs,
            held: Mutex::default(),
        };

        let failure = run_within(&agent, shell("sleep 600"), Duration::from_secs(5))
            .await
            .err();

        assert_eq!(
            failure.as_ref().and_then(Failed::message),
            Some(sentence),
            "hangs: {hangs}"
        );
    }
}

/// A background start that never reports `started` is called hung and says
/// what it had printed, so a hang shows whether any of its output arrived.
#[tokio::test(start_paused = true)]
async fn test_a_background_start_that_hangs_says_what_it_printed() {
    let agent = Unfinished {
        hangs: true,
        held: Mutex::default(),
    };

    let failure = super::run::start_background(&agent).await.err();

    assert_eq!(
        failure.as_ref().and_then(Failed::message),
        Some("the command hung, having printed \"\""),
    );
}
