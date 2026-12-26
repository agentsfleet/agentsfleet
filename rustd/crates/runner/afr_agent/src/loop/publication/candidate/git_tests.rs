//! How one command's ending, and one answer's length, become a reading or a
//! refusal; and the ways out of a sandbox that goes away.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_core::test_util::trace::{Capture, CapturedEvent};
use af_guest_wire::error::file_calls_unsupported;
use af_guest_wire::{Ending, FileContent, Listing};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use bytes::Bytes;
use tokio::io::AsyncWrite;
use tokio_util::sync::CancellationToken;

use super::{Bound, Refusal, unpacked};
use crate::fixture::checkout::REPOSITORY;
use crate::fixture::losing::{Losing, Lost};
use crate::harness::publication::candidate::candidate;

const REFUSED: &str = "[agentsfleetd_refused] The change could not be published: ";
const STOPPED: &str = "[interrupted] The run was stopped before its change was read and validated, so nothing was published.";
const UNAVAILABLE: &str =
    "[sandbox_unavailable] The task's workspace did not answer, so nothing was published.";

/// Why a reading over `agent` failed.
async fn failure(agent: &dyn GuestAgent) -> String {
    let stop = CancellationToken::new();
    let read = candidate(agent, REPOSITORY, &"a".repeat(40), &stop).await;
    read.expect_err("the reading fails").text
}

#[tokio::test]
async fn a_command_that_did_not_finish_says_what_ended_it() {
    for (process, expected) in [
        (
            ScriptedProcess::exits("", 1),
            format!("{REFUSED}Git could not read the workspace: it gave no reason."),
        ),
        (
            ScriptedProcess::ends("", Ending::OutOfMemory),
            format!("{REFUSED}Git did not finish reading the workspace: the sandbox ran out of memory."),
        ),
        (
            ScriptedProcess::ends("", Ending::Signaled(9)),
            format!("{REFUSED}Git did not finish reading the workspace: something in the sandbox ended it."),
        ),
        (
            ScriptedProcess::ends_abandoned("", Ending::Exited(0)),
            format!("{REFUSED}part of Git's answer was lost on the way out of the sandbox; ask for the publication again."),
        ),
        (
            // Longer than a reader that waits for the end can hold.
            ScriptedProcess::exits(&"x".repeat(2 * 1024 * 1024), 0),
            format!("{REFUSED}part of Git's answer was lost on the way out of the sandbox; ask for the publication again."),
        ),
        (
            ScriptedProcess::vanishes(""),
            "[interrupted] The task's workspace went away before its change was read and validated, so nothing was published.".to_owned(),
        ),
    ] {
        assert_eq!(failure(&ScriptedGuest::new([process])).await, expected);
    }
}

#[tokio::test]
async fn a_workspace_that_answers_nothing_is_unavailable() {
    assert_eq!(failure(&ScriptedGuest::new([])).await, UNAVAILABLE);
    let files_unserved = ScriptedGuest::new([ScriptedProcess::exits("", 0)]);
    assert_eq!(failure(&files_unserved).await, UNAVAILABLE);
}

// Value: protects=a person's Stop ends the reading at once and kills what it
// runs; seam=a command still open when the run is stopped, and one not begun.
#[tokio::test]
async fn a_stop_kills_the_command_that_runs_and_starts_no_other() {
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let stop = CancellationToken::new();
    let base = "a".repeat(40);
    let (read, ()) = tokio::join!(candidate(&agent, REPOSITORY, &base, &stop), async {
        while agent.spawned().is_empty() {
            tokio::task::yield_now().await;
        }
        stop.cancel();
    });
    assert_eq!(read.expect_err("stopped").text, STOPPED);
    assert_eq!(agent.killed(), [ProcessId::new(1)]);

    let read = candidate(&agent, REPOSITORY, &base, &stop).await;
    assert_eq!(read.expect_err("stopped").text, STOPPED);
    assert_eq!(agent.spawned().len(), 1, "no command follows a stop");
}

// Value: protects=an operator learns that a command may still run after a
// Stop; seam=a sandbox whose link goes with the kill.
#[tokio::test]
async fn a_command_a_stop_could_not_kill_is_recorded() {
    let scripted = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let agent = Losing {
        agent: &scripted,
        lost: Lost::Kill,
    };
    let stop = CancellationToken::new();
    let records = Capture::install();
    let base = "a".repeat(40);
    let (read, ()) = tokio::join!(candidate(&agent, REPOSITORY, &base, &stop), async {
        while scripted.spawned().is_empty() {
            tokio::task::yield_now().await;
        }
        stop.cancel();
    });

    assert_eq!(read.expect_err("stopped").text, STOPPED);
    let record = records.only("publication_command_kill_failed");
    assert_eq!(record.field("error_code"), Some("UZ-INTERNAL-003"));
    assert!(record.field("reason").is_some(), "{record:?}");
}

/// Which call of a sandbox whose commands all succeed goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broken {
    Write,
    Export,
    /// The export neither ends nor fails.
    ExportHangs,
}

/// A sandbox whose commands print nothing and succeed.
#[derive(Debug)]
struct Quiet {
    broken: Broken,
    stop: CancellationToken,
}

#[async_trait::async_trait]
impl GuestAgent for Quiet {
    async fn spawn(&self, spawn: &Spawn) -> af_guest_wire::Result<Process> {
        ScriptedGuest::new([ScriptedProcess::exits("", 0)])
            .spawn(spawn)
            .await
    }
    async fn write(&self, _: ProcessId, _: Bytes) -> af_guest_wire::Result<()> {
        Err(file_calls_unsupported())
    }
    async fn kill(&self, _: ProcessId) -> af_guest_wire::Result<()> {
        Err(file_calls_unsupported())
    }
    async fn read_file(&self, _: &str, _: u64) -> af_guest_wire::Result<FileContent> {
        Err(af_guest_wire::error::not_found(
            std::io::ErrorKind::NotFound.into(),
        ))
    }
    async fn write_file(&self, _: &str, _: Bytes) -> af_guest_wire::Result<()> {
        if self.broken == Broken::Write {
            return Err(file_calls_unsupported());
        }
        Ok(())
    }
    async fn list_dir(&self, _: &str) -> af_guest_wire::Result<Listing> {
        Ok(Listing::default())
    }
    async fn export(
        &self,
        _: &[&str],
        _: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> af_guest_wire::Result<()> {
        if self.broken == Broken::ExportHangs {
            self.stop.cancel();
            std::future::pending::<()>().await;
        }
        Err(file_calls_unsupported())
    }
}

#[tokio::test]
async fn an_answer_that_never_leaves_the_sandbox_is_never_a_smaller_change() {
    for (broken, expected) in [
        (Broken::Write, UNAVAILABLE),
        (Broken::Export, UNAVAILABLE),
        (Broken::ExportHangs, STOPPED),
    ] {
        let stop = CancellationToken::new();
        let agent = Quiet {
            broken,
            stop: stop.clone(),
        };
        let records = Capture::install();
        let read = candidate(&agent, REPOSITORY, &"a".repeat(40), &stop).await;
        assert_eq!(read.expect_err("no answer").text, expected, "{broken:?}");
        // A stopped run starts no command, so its scratch folder stays too.
        let left = |event: &CapturedEvent| {
            event.field("event") == Some("publication_scratch_remove_failed")
        };
        let recorded = records.events().iter().any(left);
        assert_eq!(recorded, broken == Broken::ExportHangs, "{broken:?}");
    }
}

/// A tar stream holding `entry` with `body`.
fn packed(kind: tar::EntryType, body: &[u8]) -> Vec<u8> {
    let mut header = tar::Header::new_gnu();
    header.set_path("answer").expect("a short name");
    header.set_entry_type(kind);
    header.set_size(u64::try_from(body.len()).expect("a small body"));
    header.set_mode(0o644);
    header.set_cksum();
    let mut stream = tar::Builder::new(Vec::new());
    stream.append(&header, body).expect("a stream in memory");
    stream.into_inner().expect("a stream in memory")
}

// Value: protects=a file with a piece missing is never read as the shorter file
// it looks like; seam=the exported stream cut inside its file, before it and
// after it, a stream holding no file, and one past the bound.
#[test]
fn an_answer_is_read_whole_or_refused() {
    let past = |bytes| Refusal::TooLarge {
        bytes,
        largest: None,
    };
    let bound = Bound {
        bytes: 200_000,
        past,
    };
    let mut body = b"head".to_vec();
    body.resize(150_000, 0);
    body.extend_from_slice(b"tail");
    let whole = packed(tar::EntryType::Regular, &body);

    assert_eq!(unpacked(&whole, bound), Ok(body.clone()));
    for cut in [0, 100, 512, 100_000] {
        let shorter = whole.get(..cut).expect("a shorter stream");
        assert_eq!(unpacked(shorter, bound), Err(Refusal::Incomplete), "{cut}");
    }
    let folder = packed(tar::EntryType::Directory, &[]);
    assert_eq!(unpacked(&folder, bound), Err(Refusal::Incomplete));
    body.resize(200_001, 1);
    let long = packed(tar::EntryType::Regular, &body);
    assert_eq!(unpacked(&long, bound), Err(past(200_001)));
}
