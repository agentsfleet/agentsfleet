//! A process its leader left behind, in a sub-cgroup of its own, is still the
//! tenant's: what it prints arrives while it runs, and a stop or a deadline
//! ends it.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::File;
use std::sync::Arc;
use std::time::Duration;

use af_core::test_util::trace::Capture;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use bytes::Bytes;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::launch::ProcessPlacement;
use super::ProcessRun;
use super::group::EVENT_SUBCGROUP_CLEANUP_FAILED;
use super::tests::{PATIENCE, QUEUED, SH, started_within};
use af_guest_wire::protocol::{NOTIFY_EXITED, NOTIFY_OUTPUT};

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
