#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::{self, OpenOptions};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_guest_wire::Sizes;
use afg_agent::{Entry, InnerEnvironment, LeafFreezer, Tenant};
use afr_engine::{Allowlist, Limits};
use afr_guest_client::Client;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::UnixStream;

use super::{resolve, sync_deadline, synced};
use crate::config::{
    Binaries, DISK_OVERCOMMIT, FIRST_JAIL_ID, FirecrackerTuning, MEMORY_OVERCOMMIT,
    MONITOR_OVERHEAD_BYTES, WRITE_CACHE_BYTES,
};

/// A guest's inner environment holding the hosts file it was given last.
#[derive(Debug, Default)]
struct Guest {
    hosts: Mutex<String>,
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
fn serving(root: &Path, guest: &Arc<Guest>) -> Client {
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let server = afg_agent::streamed(on_runtime(theirs))
        .with_inner(Arc::clone(guest) as Arc<dyn InnerEnvironment>);
    let workspace = root.to_owned();
    tokio::spawn(async move { server.serve(&workspace).await });
    Client::connected(ours, Sizes::DEFAULT).unwrap()
}

/// A tenant leaf's freezer: it records each request in order, and fails its
/// freezes when told to, as a leaf that never settles does.
#[derive(Debug, Default)]
struct Leaf {
    asked: Mutex<Vec<&'static str>>,
    refuses_freeze: bool,
}

impl Leaf {
    /// Each request it was asked, in order.
    fn asked(&self) -> Vec<&'static str> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn ask(&self, request: &'static str) {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request);
    }
}

impl LeafFreezer for Leaf {
    fn freeze(&self) -> io::Result<()> {
        self.ask("freeze");
        if self.refuses_freeze {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        Ok(())
    }

    fn thaw(&self) -> io::Result<()> {
        self.ask("thaw");
        Ok(())
    }
}

/// A tenant over plain files standing in for the leaf's, frozen by `freezer`,
/// and the directory that holds them.
fn tenant(freezer: Arc<Leaf>) -> (tempfile::TempDir, Arc<Tenant>) {
    let dir = tempfile::tempdir().unwrap();
    let opened = |name: &str, content: &str| -> OwnedFd {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        let file = OpenOptions::new().read(true).write(true).open(path);
        file.unwrap().into()
    };
    let tenant = Tenant::new(
        opened("cgroup.procs", ""),
        opened("memory.events", "oom_kill 0\n"),
        opened("pids.events", "max 0\n"),
        freezer,
    )
    .unwrap();
    (dir, Arc::new(tenant))
}

/// A client of a guest agent serving `root`, every process it starts placed
/// in `tenant`'s leaf, and each method the client calls, in the order the
/// guest agent is sent them: a relay between the two reads every call's line
/// on its way.
fn tapped(root: &Path, tenant: Arc<Tenant>) -> (Client, Arc<Mutex<Vec<String>>>) {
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
            heard.lock().unwrap().push(method.unwrap().to_owned());
            let line = format!("{line}\n");
            to_agent.write_all(line.as_bytes()).await.unwrap();
        }
    });
    (Client::connected(ours, Sizes::DEFAULT).unwrap(), called)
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
    let freezer = Arc::new(Leaf::default());
    let (_leaf, tenant) = tenant(Arc::clone(&freezer));
    let (client, _called) = tapped(root.path(), tenant);

    let outran = synced(&client, Duration::ZERO).await.unwrap_err();

    assert_eq!(
        outran.told(),
        "the sandbox's guest agent failed: the guest agent did not answer fs/sync in time"
    );
    assert_eq!(freezer.asked(), ["freeze"]);
}

/// A park stops every tenant process before the guest's writes are flushed,
/// so none writes behind the flush, and flushes from the guest agent, outside
/// the leaf it froze: a process placed in a frozen leaf never runs. Nothing
/// thaws the leaf, which stays frozen until the monitor's end.
#[tokio::test]
async fn a_park_freezes_the_tenant_leaf_before_it_flushes_and_leaves_it_frozen() {
    let root = tempfile::tempdir().unwrap();
    let freezer = Arc::new(Leaf::default());
    let (_leaf, tenant) = tenant(Arc::clone(&freezer));
    let (client, called) = tapped(root.path(), tenant);

    synced(&client, Duration::from_secs(60)).await.unwrap();

    assert_eq!(*called.lock().unwrap(), ["env/freeze", "fs/sync"]);
    assert_eq!(freezer.asked(), ["freeze"]);
}

/// A leaf that will not freeze fails the park before anything is flushed: a
/// tenant process still running could write behind the flush.
#[tokio::test]
async fn a_leaf_that_will_not_freeze_fails_the_park_before_any_flush() {
    let root = tempfile::tempdir().unwrap();
    let freezer = Arc::new(Leaf {
        refuses_freeze: true,
        ..Leaf::default()
    });
    let (_leaf, tenant) = tenant(Arc::clone(&freezer));
    let (client, called) = tapped(root.path(), tenant);

    let unfrozen = synced(&client, Duration::from_secs(60)).await.unwrap_err();

    let told = unfrozen.told();
    assert!(
        told.contains("the tenant leaf could not be frozen"),
        "{told}"
    );
    assert_eq!(*called.lock().unwrap(), ["env/freeze"]);
    assert_eq!(freezer.asked(), ["freeze", "thaw"]);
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
