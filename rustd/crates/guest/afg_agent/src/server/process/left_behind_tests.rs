//! A process its leader left behind, in a sub-cgroup of its own, is still the
//! tenant's: what it prints arrives while it runs, and a stop or a deadline
//! ends it.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::File;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_core::test_util::trace::Capture;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use bytes::Bytes;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::launch::ProcessPlacement;
use super::ProcessRun;
use super::group::{EVENT_SUBCGROUP_CLEANUP_FAILED, wait_subcgroup_or_stop};
use super::tests::{PATIENCE, QUEUED, SH, started_within};
use af_guest_wire::protocol::{NOTIFY_EXITED, NOTIFY_OUTPUT};
use af_guest_wire::{Chunk, Ending, SIGKILL, Stream};

/// A sub-cgroup that still holds a process.
#[derive(Debug)]
struct Populated;

impl ProcessPlacement for Populated {
    fn enter_fd(&self) -> std::io::Result<Option<File>> {
        Ok(None)
    }

    fn is_populated(&self) -> std::io::Result<bool> {
        Ok(true)
    }

    fn cgroup_name(&self) -> Option<&str> {
        Some("proc-0")
    }
}

/// An empty sub-cgroup the kernel will not remove.
#[derive(Debug)]
struct Unremovable;

impl ProcessPlacement for Unremovable {
    fn enter_fd(&self) -> std::io::Result<Option<File>> {
        Ok(None)
    }

    fn kill_and_remove(&self) -> std::io::Result<()> {
        Err(std::io::Error::other("still busy"))
    }

    fn cgroup_name(&self) -> Option<&str> {
        Some("proc-0")
    }
}

/// A sub-cgroup whose last process is gone when the test says so.
#[derive(Debug)]
struct Draining(Mutex<std::sync::mpsc::Receiver<()>>);

impl ProcessPlacement for Draining {
    fn enter_fd(&self) -> std::io::Result<Option<File>> {
        Ok(None)
    }

    fn kill_and_remove(&self) -> std::io::Result<()> {
        let drained = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        drained.recv().map_err(std::io::Error::other)
    }

    fn cgroup_name(&self) -> Option<&str> {
        Some("proc-0")
    }
}

/// `script` under a shell that ends at once and leaves its process behind.
fn leaving(script: &str, timeout_ms: Option<u64>) -> (ProcessRun, tempfile::TempDir) {
    let (mut run, root) = started_within(&[SH, "-c", &format!("({script}) &")], timeout_ms);
    run.proc_placement = Arc::new(Populated);
    (run, root)
}

/// The next message the driver wrote.
async fn next(written: &mut mpsc::Receiver<Bytes>) -> Value {
    let line = tokio::time::timeout(PATIENCE, written.recv()).await;
    serde_json::from_slice(&line.unwrap().unwrap()).unwrap()
}

/// The last message the driver wrote, its `process/exited`, by the ending's kind.
async fn ending(mut written: mpsc::Receiver<Bytes>) -> Value {
    let mut last = next(&mut written).await;
    while last["method"] != NOTIFY_EXITED {
        last = next(&mut written).await;
    }
    last["params"]["ending"]["kind"].take()
}

#[tokio::test]
async fn what_it_prints_arrives_while_it_runs() {
    let (run, _root) = leaving("sleep 0.2; echo ready; exec sleep 600", None);
    let (lines, mut written) = mpsc::channel(QUEUED);
    let stop = CancellationToken::new();
    let driving = tokio::spawn(run.drive(1, stop.clone(), lines));

    let printed = next(&mut written).await;
    assert_eq!(printed["method"], NOTIFY_OUTPUT);
    let data = BASE64_STANDARD.decode(printed["params"]["data"].as_str().unwrap());
    assert_eq!(data.unwrap(), b"ready\n");
    assert!(!driving.is_finished(), "it still runs");
    stop.cancel();
    assert_eq!(ending(written).await, "signaled");
}

/// A process that never stops printing is ended while the writer is behind,
/// by a stop and by its deadline alike.
#[tokio::test]
async fn a_stop_or_a_deadline_ends_it_while_the_writer_is_behind() {
    for (timeout_ms, kind) in [(None, "signaled"), (Some(300), "timed_out")] {
        let (run, _root) = leaving("exec /usr/bin/yes", timeout_ms);
        let (lines, written) = mpsc::channel(QUEUED);
        let stop = CancellationToken::new();
        let _driving = tokio::spawn(run.drive(2, stop.clone(), lines));
        tokio::time::timeout(PATIENCE, async {
            while written.len() < QUEUED {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        if timeout_ms.is_none() {
            stop.cancel();
        }
        assert_eq!(ending(written).await, kind);
    }
}

/// A chunk the wait took while the writer was behind is handed back for the
/// drain, whether a stop or the deadline ended the wait.
#[tokio::test]
async fn a_stop_or_a_deadline_hands_back_the_chunk_the_writer_had_not_taken() {
    for (by_stop, ended) in [(true, Ending::Signaled(SIGKILL)), (false, Ending::TimedOut)] {
        let placement: Arc<dyn ProcessPlacement> = Arc::new(Populated);
        let (lines, _unread) = mpsc::channel(1);
        lines.send(Bytes::new()).await.unwrap();
        let (printing, mut output) = mpsc::channel(1);
        let late = Chunk {
            stream: Stream::Stdout,
            data: Bytes::from_static(b"late"),
        };
        printing.send(late).await.unwrap();
        let (stop, lapse) = (CancellationToken::new(), CancellationToken::new());
        let deadline = lapse.cancelled();
        tokio::pin!(deadline);

        let waiting = wait_subcgroup_or_stop(
            &placement,
            &mut output,
            (&lines, 4),
            &stop,
            deadline.as_mut(),
            Ending::Exited(0),
        );
        let interrupt = async {
            // The wait holds the chunk once the queue it came from has room again.
            while printing.capacity() == 0 {
                tokio::task::yield_now().await;
            }
            if by_stop {
                stop.cancel();
            } else {
                lapse.cancel();
            }
        };
        let ((ending, held), ()) = tokio::join!(waiting, interrupt);

        assert!(ending == ended, "by a stop: {by_stop}");
        assert_eq!(held.unwrap().data, b"late"[..]);
    }
}

// Value: protects=the host may delete what a program stored as soon as it hears
// the program ended; fails_when=the exit is told while a process of its
// sub-cgroup still runs, and could write again; seam=the driver over a placement
// that drains when told.
#[tokio::test]
async fn the_exit_is_told_only_once_every_process_of_the_program_is_gone() {
    let (drained, draining) = std::sync::mpsc::channel();
    let (mut run, _root) = started_within(&[SH, "-c", "exit 0"], None);
    run.proc_placement = Arc::new(Draining(Mutex::new(draining)));
    let (lines, mut written) = mpsc::channel(QUEUED);
    let driving = tokio::spawn(run.drive(5, CancellationToken::new(), lines));

    let early = tokio::time::timeout(Duration::from_millis(300), written.recv()).await;
    assert!(early.is_err(), "told while a process still runs: {early:?}");

    drained.send(()).unwrap();
    assert_eq!(ending(written).await, "exited");
    driving.await.unwrap();
}

/// A sub-cgroup that cannot be removed is told of, and costs the command nothing.
#[tokio::test]
async fn a_sub_cgroup_that_stays_is_logged_and_the_exit_still_arrives() {
    let capture = Capture::install();
    let (mut run, _root) = started_within(&[SH, "-c", "exit 0"], None);
    run.proc_placement = Arc::new(Unremovable);
    let (lines, written) = mpsc::channel(QUEUED);

    run.drive(3, CancellationToken::new(), lines).await;

    let logged = capture.only(EVENT_SUBCGROUP_CLEANUP_FAILED);
    assert_eq!(logged.field("reason"), Some("still busy"));
    assert_eq!(ending(written).await, "exited");
}
