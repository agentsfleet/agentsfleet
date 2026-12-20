#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]
//! What a boot holds, and what its release says when a piece will not go.

use std::fs;

use af_core::test_util::trace::Capture;
use afr_cgroup::RunCgroup;
use rustix::process::{Pid, WaitOptions};

use super::Parts;
use crate::engine::prepare_tests::{ID, engine, kept};

/// A monitor whose status the host cannot read, because something else
/// reaped it, is told as ended with that reason: the first look says so, and
/// every look after it finds nothing held.
#[tokio::test]
async fn a_monitor_whose_status_cannot_be_read_is_ended_with_the_reason() {
    let child = tokio::process::Command::new("/usr/bin/true")
        .spawn()
        .unwrap();
    let pid = Pid::from_raw(i32::try_from(child.id().unwrap()).unwrap()).unwrap();
    rustix::process::waitpid(Some(pid), WaitOptions::empty()).unwrap();
    let mut parts = Parts::default();
    parts.child = std::sync::Mutex::new(Some(child));
    let mut told = Vec::new();

    let first = parts.running(|how| told.push(how.to_owned()));
    let later = parts.running(|how| told.push(how.to_owned()));

    assert!(!first && !later);
    assert_eq!(told.len(), 1, "only the first look says how it ended");
    assert!(
        told.first()
            .is_some_and(|how| how.contains("No child processes")),
        "{told:?}"
    );
    assert_eq!(parts.monitor_pid(), None);
}

/// A cgroup that will not go is logged under its sandbox and left for the
/// boot sweep; the release goes on and holds nothing after it.
#[tokio::test]
async fn a_release_logs_a_piece_it_could_not_remove_and_holds_nothing_after() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), "/usr/bin/true");
    let kept = kept(&engine, ID);
    // A plain directory takes the kill file, then refuses removal with it inside.
    let cgroup = root.path().join("cgroup").join(ID);
    fs::create_dir_all(&cgroup).unwrap();
    let mut parts = Parts::default();
    parts.cgroup = Some(RunCgroup::leftover(cgroup.clone()));
    parts.jail = Some(engine.shared.jails.claim().unwrap());
    let capture = Capture::install();

    parts.release(&kept).await;

    let logged = capture.only("sandbox_teardown_failed");
    assert_eq!(logged.field("sandbox_id"), Some(ID));
    assert!(cgroup.join("cgroup.kill").exists(), "left for the sweep");
    assert!(parts.cgroup.is_none() && parts.jail.is_none());
}

/// Dropping parts with a live monitor kills it; `open_monitor_pidfd` opens a
/// live monitor and returns `None` once empty or already exited.
#[tokio::test]
async fn dropping_parts_kills_live_monitor_and_open_monitor_pidfd_tracks_it() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), "/usr/bin/true");
    let cgroup = root.path().join("cgroup").join(ID);
    fs::create_dir_all(&cgroup).unwrap();

    assert!(Parts::default().open_monitor_pidfd().unwrap().is_none());

    let mut exited = tokio::process::Command::new("/usr/bin/true")
        .spawn()
        .unwrap();
    let _status = exited.wait().await.unwrap();
    let mut done_parts = Parts::default();
    done_parts.child = std::sync::Mutex::new(Some(exited));
    assert!(done_parts.open_monitor_pidfd().unwrap().is_none());

    let child = tokio::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let mut parts = Parts::default();
    parts.child = std::sync::Mutex::new(Some(child));
    parts.cgroup = Some(RunCgroup::leftover(cgroup.clone()));
    parts.jail = Some(engine.shared.jails.claim().unwrap());

    assert!(parts.open_monitor_pidfd().unwrap().is_some());
    drop(parts);
    assert!(cgroup.join("cgroup.kill").exists());

    let bare_child = tokio::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let mut bare = Parts::default();
    bare.child = std::sync::Mutex::new(Some(bare_child));
    drop(bare);
}
