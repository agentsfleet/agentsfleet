//! The tenant leaf's freeze and thaw: through the freezer the guest handed
//! in, a failed freeze thawed before it is answered, and refused outright
//! where there is no leaf.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::{self, File, OpenOptions};
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::{Hold, Inherit, LeafFreezer, Placement, Tenant};

/// A freezer standing in for the guest's: it records each request in order
/// and fails the freezes it is told to.
#[derive(Debug, Default)]
pub(crate) struct Recorded {
    asked: Mutex<Vec<&'static str>>,
    refuses_freeze: bool,
    /// How many thaws, from the first, fail.
    refused_thaws: AtomicUsize,
}

impl Recorded {
    /// One that freezes and thaws, shared as a tenant holds it.
    pub(crate) fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// One whose every freeze fails, as a leaf that never settles does.
    pub(crate) fn refusing() -> Arc<Self> {
        Arc::new(Self {
            refuses_freeze: true,
            ..Self::default()
        })
    }

    /// One whose first `thaws` thaws fail, as a leaf that is slow to settle.
    pub(crate) fn failing_thaws(thaws: usize) -> Arc<Self> {
        Arc::new(Self {
            refused_thaws: AtomicUsize::new(thaws),
            ..Self::default()
        })
    }

    /// Each request it was asked, in order.
    pub(crate) fn asked(&self) -> Vec<&'static str> {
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

impl LeafFreezer for Recorded {
    fn freeze(&self) -> io::Result<()> {
        self.ask("freeze");
        if self.refuses_freeze {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        Ok(())
    }

    fn thaw(&self) -> io::Result<()> {
        self.ask("thaw");
        let refused = self
            .refused_thaws
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            });
        match refused {
            Ok(_left) => Err(io::Error::from(io::ErrorKind::TimedOut)),
            Err(_none_left) => Ok(()),
        }
    }
}

/// A tenant over plain files standing in for the leaf's, frozen by
/// `freezer`; its `cgroup.procs` is in the directory answered beside it.
pub(crate) fn tenant(freezer: Arc<Recorded>) -> (tempfile::TempDir, Tenant) {
    let dir = tempfile::tempdir().unwrap();
    let procs = dir.path().join("cgroup.procs");
    let events = dir.path().join("memory.events");
    let pids_events = dir.path().join("pids.events");
    fs::write(&procs, "").unwrap();
    fs::write(&events, "oom_kill 0\n").unwrap();
    fs::write(&pids_events, "max 0\n").unwrap();
    let procs = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&procs)
        .unwrap();
    let tenant = Tenant::new(
        procs.into(),
        File::open(&events).unwrap().into(),
        File::open(&pids_events).unwrap().into(),
        freezer,
    )
    .unwrap();
    (dir, tenant)
}

#[test]
fn a_tenant_freezes_and_thaws_its_leaf_through_the_freezer_it_was_given() {
    let freezer = Recorded::shared();
    let (_dir, tenant) = tenant(Arc::clone(&freezer));

    tenant.freeze().unwrap();
    tenant.thaw().unwrap();

    assert_eq!(freezer.asked(), ["freeze", "thaw"]);
}

/// A freeze that did not settle may hold part of the leaf, so it is thawed
/// before the refusal goes back: a failed pause holds no tenant process.
#[test]
fn a_failed_freeze_is_thawed_before_it_is_refused() {
    let freezer = Recorded::refusing();
    let (_dir, tenant) = tenant(Arc::clone(&freezer));

    let refused = tenant.freeze().unwrap_err();

    assert_eq!(freezer.asked(), ["freeze", "thaw"]);
    assert!(!refused.is_no_tenant_leaf());
    assert!(
        refused
            .wire_message()
            .starts_with("the tenant leaf could not be frozen"),
        "{}",
        refused.wire_message()
    );
}

/// A frozen leaf, and one whose thaw failed, refuse to place a process,
/// which would stop before it execs; the thaw is owed until one succeeds,
/// and a failed freeze whose thaw failed too owes it as well.
#[test]
fn a_leaf_is_held_until_a_thaw_succeeds_and_places_nothing_meanwhile() {
    let stuck = Arc::new(Recorded {
        refuses_freeze: true,
        refused_thaws: AtomicUsize::new(1),
        ..Recorded::default()
    });
    let (_stuck_dir, stuck_tenant) = tenant(stuck);
    let (_dir, tenant) = tenant(Recorded::failing_thaws(1));
    let mut seen = vec![tenant.hold()];

    tenant.freeze().unwrap();
    seen.push(tenant.hold());
    let frozen_check = tenant.check().unwrap_err();
    tenant.thaw().unwrap_err();
    seen.push(tenant.hold());
    let owed_check = tenant.check().unwrap_err();
    tenant.thaw().unwrap();
    seen.push(tenant.hold());
    stuck_tenant.freeze().unwrap_err();

    assert_eq!(seen, [Hold::Thawed, Hold::Frozen, Hold::Owed, Hold::Thawed]);
    for refused in [&frozen_check, &owed_check] {
        assert!(
            refused
                .wire_message()
                .starts_with("the tenant leaf could not be thawed"),
            "{}",
            refused.wire_message()
        );
    }
    tenant.check().unwrap();
    assert_eq!(stuck_tenant.hold(), Hold::Owed);
    assert_eq!(Inherit.hold(), Hold::Thawed);
}

/// With no leaf there is nothing to freeze, and the refusal says so, apart
/// from a freeze that failed.
#[test]
fn an_agent_with_no_leaf_refuses_to_freeze_or_thaw() {
    let frozen = Inherit.freeze().unwrap_err();
    let thawed = Inherit.thaw().unwrap_err();

    assert!(frozen.is_no_tenant_leaf());
    assert!(thawed.is_no_tenant_leaf());
}
