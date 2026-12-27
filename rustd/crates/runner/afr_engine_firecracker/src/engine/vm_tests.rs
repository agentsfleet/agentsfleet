#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::{self, OpenOptions};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_cgroup::Freezer;
use af_guest_wire::Sizes;
use afg_agent::{Entry, InnerEnvironment, Tenant};
use afr_engine::{Allowlist, Generation, Limits, ParkMode, Parked as _};
use afr_guest_client::Client;
use rustix::process::Pid;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::UnixStream;

use super::{Stopped, Vm, ended, open_pidfd, resolve, sync_deadline, synced};
use crate::config::{
    Binaries, DISK_OVERCOMMIT, FIRST_JAIL_ID, FirecrackerTuning, MEMORY_OVERCOMMIT,
    MONITOR_OVERHEAD_BYTES, WRITE_CACHE_BYTES,
};
use crate::engine::build::settled;
use crate::engine::parts::Parts;
use crate::engine::prepare_tests::{ID, engine, kept};

/// A guest's inner environment holding the hosts file it was given last.
#[derive(Debug, Default)]
pub(super) struct Guest {
    pub(super) hosts: Mutex<String>,
}

impl InnerEnvironment for Guest {
    fn entry(&self, _cwd: &Path) -> io::Result<Entry> {
        Ok(Box::new(|| Ok(())))
    }

    fn leave(&self) -> io::Result<()> {
        Ok(())
    }

    fn renew(&self) -> io::Result<()> {
        Ok(())
    }

    fn hosts(&self, file: &str) -> io::Result<()> {
        file.clone_into(&mut self.hosts.lock().unwrap_or_else(PoisonError::into_inner));
        Ok(())
    }
}

/// One end of a socket pair, on the runtime.
fn on_runtime(end: std::os::unix::net::UnixStream) -> UnixStream {
    end.set_nonblocking(true).unwrap();
    UnixStream::from_std(end).unwrap()
}

/// A client of a guest agent serving `root`, inside `guest`.
pub(super) fn serving(root: &Path, guest: &Arc<Guest>) -> Client {
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let server = afg_agent::streamed(on_runtime(theirs))
        .with_inner(Arc::clone(guest) as Arc<dyn InnerEnvironment>);
    let workspace = root.to_owned();
    tokio::spawn(async move { server.serve(&workspace).await });
    Client::connected(ours, Sizes::DEFAULT).unwrap()
}

/// A tenant over plain files standing in for the leaf's, and the directory
/// that holds them. Its `cgroup.events` reports the leaf `frozen` or not and
/// nothing changes it, so a freeze settles at once on a leaf that reports
/// itself frozen and fails, a second later, on one that does not.
fn tenant(frozen: bool) -> (tempfile::TempDir, Arc<Tenant>) {
    let dir = tempfile::tempdir().unwrap();
    let opened = |name: &str, content: &str| -> OwnedFd {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        let file = OpenOptions::new().read(true).write(true).open(path);
        file.unwrap().into()
    };
    let procs = opened("cgroup.procs", "");
    let events = opened("memory.events", "oom_kill 0\n");
    let pids_events = opened("pids.events", "max 0\n");
    fs::write(dir.path().join("cgroup.freeze"), "").unwrap();
    let settled = format!("frozen {}\n", u8::from(frozen));
    fs::write(dir.path().join("cgroup.events"), settled).unwrap();
    let freezer = Freezer::opened(dir.path()).unwrap();
    let tenant = Tenant::new(procs, events, pids_events, freezer).unwrap();
    (dir, Arc::new(tenant))
}

/// What the leaf's freezer was asked last: `1` to freeze, `0` to thaw.
fn asked(leaf: &tempfile::TempDir) -> String {
    fs::read_to_string(leaf.path().join("cgroup.freeze")).unwrap()
}

/// A client of a guest agent serving `root`, every process it starts placed
/// in `tenant`'s leaf, and each method the client calls, in the order the
/// guest agent is sent them: a relay between the two reads every call's line
/// on its way. When `stall_method` is named, matching calls are recorded and
/// held unanswered so deadline tests do not race an immediate guest reply.
fn tapped_with_stall(
    root: &Path,
    tenant: Arc<Tenant>,
    stall_method: Option<&'static str>,
) -> (Client, Arc<Mutex<Vec<String>>>) {
    let (ours, relayed) = std::os::unix::net::UnixStream::pair().unwrap();
    let (relaying, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let server = afg_agent::streamed(on_runtime(theirs)).with_tenant(tenant);
    let workspace = root.to_owned();
    tokio::spawn(async move { server.serve(&workspace).await });
    let (from_client, mut to_client) = on_runtime(relayed).into_split();
    let (mut from_agent, mut to_agent) = on_runtime(relaying).into_split();
    tokio::spawn(async move { tokio::io::copy(&mut from_agent, &mut to_client).await });
    let called = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&called);
    tokio::spawn(async move {
        let mut lines = BufReader::new(from_client).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let call: serde_json::Value = serde_json::from_str(&line).unwrap();
            let method = call.get("method").and_then(serde_json::Value::as_str);
            let name = method.unwrap().to_owned();
            heard.lock().unwrap().push(name.clone());
            if stall_method == Some(name.as_str()) {
                std::future::pending::<()>().await;
            }
            let line = format!("{line}\n");
            to_agent.write_all(line.as_bytes()).await.unwrap();
        }
    });
    (Client::connected(ours, Sizes::DEFAULT).unwrap(), called)
}

fn tapped(root: &Path, tenant: Arc<Tenant>) -> (Client, Arc<Mutex<Vec<String>>>) {
    tapped_with_stall(root, tenant, None)
}

/// An allowed plan changed to another hands the guest the new allowlist's
/// hosts file whole: the new name resolves there, and the old one no longer.
#[tokio::test]
async fn an_allowed_plan_changed_to_another_sends_the_new_hosts_file() {
    let root = tempfile::tempdir().unwrap();
    let guest = Arc::new(Guest::default());
    let client = serving(root.path(), &guest);
    let at = |name: &str, last| (name.to_owned(), Ipv4Addr::new(203, 0, 113, last));
    let first = Allowlist::new(vec![at("first.example", 7)]).unwrap();
    let moved = Allowlist::new(vec![at("moved.example", 9)]).unwrap();

    resolve(&client, &first).await.unwrap();
    resolve(&client, &moved).await.unwrap();

    let held = guest.hosts.lock().unwrap().clone();
    assert_eq!(held, moved.hosts_file());
    assert!(!held.contains("first.example"), "{held}");
}

/// A flush still unanswered at its deadline fails the park, naming the call,
/// rather than holding it; the leaf it froze stays frozen for the monitor's
/// end.
#[tokio::test]
async fn a_sync_past_its_deadline_fails_the_park() {
    let root = tempfile::tempdir().unwrap();
    let (leaf, tenant) = tenant(true);
    let (client, _called) = tapped_with_stall(root.path(), tenant, Some("fs/sync"));

    let outran = synced(&client, Duration::from_millis(25))
        .await
        .unwrap_err();

    assert_eq!(
        outran.told(),
        "the sandbox's guest agent failed: the guest agent did not answer fs/sync in time"
    );
    assert_eq!(asked(&leaf), "1");
}

/// A park stops every tenant process before the guest's writes are flushed,
/// so none writes behind the flush, and flushes from the guest agent, outside
/// the leaf it froze: a process placed in a frozen leaf never runs. Nothing
/// thaws the leaf, which stays frozen until the monitor's end.
#[tokio::test]
async fn a_park_freezes_the_tenant_leaf_before_it_flushes_and_leaves_it_frozen() {
    let root = tempfile::tempdir().unwrap();
    let (leaf, tenant) = tenant(true);
    let (client, called) = tapped(root.path(), tenant);

    synced(&client, Duration::from_secs(60)).await.unwrap();

    assert_eq!(*called.lock().unwrap(), ["env/freeze", "fs/sync"]);
    assert_eq!(asked(&leaf), "1");
}

/// A leaf that will not freeze fails the park before anything is flushed: a
/// tenant process still running could write behind the flush.
#[tokio::test]
async fn a_leaf_that_will_not_freeze_fails_the_park_before_any_flush() {
    let root = tempfile::tempdir().unwrap();
    let (leaf, tenant) = tenant(false);
    let (client, called) = tapped(root.path(), tenant);

    let unfrozen = synced(&client, Duration::from_secs(60)).await.unwrap_err();

    let told = unfrozen.told();
    assert!(
        told.contains("the tenant leaf could not be frozen"),
        "{told}"
    );
    assert_eq!(*called.lock().unwrap(), ["env/freeze"]);
    assert_eq!(asked(&leaf), "0", "the failed freeze was thawed");
}

/// The deadline is the guest's memory over the drive's rate, rounded up to
/// a second, and one round trip: two gibibytes at a hundred mebibytes a
/// second is twenty-one seconds, and the four-second ready timeout.
#[test]
fn the_sync_deadline_is_the_guests_memory_over_the_drive_rate_and_a_round_trip() {
    let tuning = FirecrackerTuning {
        binaries: Binaries::default(),
        first_jail_id: FIRST_JAIL_ID,
        ready_timeout: Duration::from_secs(4),
        io_bytes_per_second: 100 << 20,
        sizes: Sizes::DEFAULT,
        limits: Limits::DEFAULT,
        memory_overcommit: MEMORY_OVERCOMMIT,
        disk_overcommit: DISK_OVERCOMMIT,
        monitor_overhead_bytes: MONITOR_OVERHEAD_BYTES,
        write_cache_bytes: WRITE_CACHE_BYTES,
    };
    let granted = Limits {
        memory_bytes: 2 << 30,
        ..Limits::DEFAULT
    };
    let unthrottled = FirecrackerTuning {
        io_bytes_per_second: 0,
        ..tuning.clone()
    };

    assert_eq!(sync_deadline(&granted, &tuning), Duration::from_secs(25));
    assert_eq!(
        sync_deadline(&granted, &unthrottled),
        Duration::from_secs((2 << 30) + 4),
        "a rate of zero divides as one byte a second"
    );
}

/// A process still running is killed, and the call returns once it has
/// ended: by the kill, not by running out its sixty seconds.
#[tokio::test]
async fn ending_a_running_process_kills_it_and_returns_once_it_has_ended() {
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();

    let held = open_pidfd(pid).unwrap().unwrap();
    ended(held).await.unwrap();

    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
}

/// A process already gone needs no ending: no process holds the greatest
/// number a process identifier can be written as.
#[test]
fn ending_a_process_that_is_already_gone_succeeds() {
    assert!(
        open_pidfd(Pid::from_raw(i32::MAX).unwrap())
            .unwrap()
            .is_none()
    );
}

/// A number that names a thread is no process the kernel gives a descriptor
/// for: that refusal is the error, and is never read as the process being gone.
#[test]
fn ending_a_thread_fails_with_the_kernels_refusal() {
    let (named, tid) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        named.send(rustix::thread::gettid()).unwrap();
        held.recv()
    });

    let refused = open_pidfd(tid.recv().unwrap()).unwrap_err();

    release.send(()).unwrap();
    thread.join().unwrap().unwrap();
    // Older kernels refuse it as an invalid argument, newer ones as no such file.
    assert!(
        matches!(refused.raw_os_error(), Some(libc::EINVAL | libc::ENOENT)),
        "{refused}"
    );
}

/// A stopped sandbox is the one it was, parked by stopping, and destroying
/// it removes its directory and the disk in it.
#[tokio::test]
async fn a_stopped_sandbox_names_itself_and_its_mode_and_destroys_its_directory() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), "/usr/bin/true");
    let kept = kept(&engine, ID);
    let dir = kept.layout.dir().to_owned();
    fs::create_dir(&dir).unwrap();
    fs::write(kept.layout.image(), b"a disk").unwrap();
    let stopped = Box::new(Stopped {
        shared: Arc::clone(&engine.shared),
        kept,
    });

    assert_eq!(stopped.id().as_str(), ID);
    assert_eq!(stopped.mode(), ParkMode::Stop);
    stopped.destroy().await.unwrap();

    assert!(!dir.exists());
}

/// A boot whose plan reads back in force is the microVM; one whose plan never
/// does ends the monitor, releases what the boot made, and says which plan
/// was not in force.
#[tokio::test]
async fn a_boot_is_settled_once_its_plan_reads_back_in_force_and_released_when_it_never_does() {
    let root = tempfile::tempdir().unwrap();
    let engine = engine(root.path(), "/usr/bin/true");
    let guest = Arc::new(Guest::default());
    let booted = |plan: &Path| {
        Vm::new(
            Arc::clone(&engine.shared),
            kept(&engine, ID),
            serving(plan, &guest),
            Parts::default(),
        )
    };

    let held = settled(
        booted(root.path()),
        Generation(0),
        Duration::from_millis(50),
    )
    .await;
    let never = settled(
        booted(root.path()),
        Generation(7),
        Duration::from_millis(50),
    )
    .await;

    held.unwrap();
    assert_eq!(
        never.err().unwrap().detail(),
        "the run's egress was refused: egress plan 7 never read back in force"
    );
}
