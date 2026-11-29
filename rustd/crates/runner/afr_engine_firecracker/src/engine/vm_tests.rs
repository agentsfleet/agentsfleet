#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use std::time::Duration;

use af_guest_wire::Sizes;
use afg_agent::{Entry, InnerEnvironment};
use afr_engine::{Allowlist, Limits};
use afr_guest_client::Client;

use super::{UNSYNCED_IN_TIME, resolve, sync_deadline, synced};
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

/// A client of a guest agent serving `root`, inside `guest`.
fn serving(root: &Path, guest: &Arc<Guest>) -> Client {
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    let server = afg_agent::streamed(tokio::net::UnixStream::from_std(theirs).unwrap())
        .with_inner(Arc::clone(guest) as Arc<dyn InnerEnvironment>);
    let workspace = root.to_owned();
    tokio::spawn(async move { server.serve(&workspace).await });
    Client::connected(ours, Sizes::DEFAULT).unwrap()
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

/// A sync that ends within its deadline parks; one still running at its
/// deadline refuses the park, saying so, rather than holding it.
#[tokio::test]
async fn a_sync_past_its_deadline_fails_the_park() {
    let root = tempfile::tempdir().unwrap();
    let client = serving(root.path(), &Arc::new(Guest::default()));

    let outran = synced(&client, Duration::ZERO).await.unwrap_err();
    let ended = synced(&client, Duration::from_secs(60)).await;

    assert!(outran.detail().contains(UNSYNCED_IN_TIME), "{outran}");
    assert!(ended.is_ok(), "{ended:?}");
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
