//! The tenant leaf's freeze and thaw: through the leaf's own freezer, a failed
//! freeze thawed before it is answered, the leaf held until a thaw succeeds,
//! and refused outright where there is no leaf.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs::{self, File, OpenOptions};
use std::path::Path;

use af_cgroup::Freezer;

use super::{Inherit, Placement, Tenant};

/// What a kernel publishes for a leaf whose every process is stopped.
const SETTLED_FROZEN: &str = "populated 1\nfrozen 1\n";
/// What it publishes for one whose processes run.
const SETTLED_THAWED: &str = "populated 1\nfrozen 0\n";

/// A stand-in leaf: the five files a kernel publishes for one, as plain
/// files. Nothing settles it but [`Leaf::settle`], so a freeze or a thaw
/// asked while it reports the other state fails once the freezer stops
/// waiting, a second later.
pub(crate) struct Leaf(tempfile::TempDir);

impl Leaf {
    /// A leaf holding no process, counting no kill and no refused fork, and
    /// reporting itself thawed.
    pub(crate) fn new() -> Self {
        let leaf = Self(tempfile::tempdir().unwrap());
        for (file, rendered) in [
            ("cgroup.procs", ""),
            ("memory.events", "oom_kill 0\n"),
            ("pids.events", "max 0\n"),
            ("cgroup.freeze", ""),
            ("cgroup.events", SETTLED_THAWED),
        ] {
            fs::write(leaf.path().join(file), rendered).unwrap();
        }
        leaf
    }

    /// Where its files are.
    pub(crate) fn path(&self) -> &Path {
        self.0.path()
    }

    /// A tenant over its files, as the guest opens one.
    pub(crate) fn tenant(&self) -> Tenant {
        let procs = OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.path().join("cgroup.procs"))
            .unwrap();
        Tenant::new(
            procs.into(),
            File::open(self.path().join("memory.events"))
                .unwrap()
                .into(),
            File::open(self.path().join("pids.events")).unwrap().into(),
            Freezer::opened(self.path()).unwrap(),
        )
        .unwrap()
    }

    /// Has the leaf report itself frozen, or thawed, as a kernel does once
    /// every process in it has stopped, or runs on.
    pub(crate) fn settle(&self, frozen: bool) {
        let rendered = if frozen {
            SETTLED_FROZEN
        } else {
            SETTLED_THAWED
        };
        fs::write(self.path().join("cgroup.events"), rendered).unwrap();
    }

    /// What its freezer was asked last: `1` to freeze, `0` to thaw, nothing
    /// yet.
    pub(crate) fn asked(&self) -> String {
        fs::read_to_string(self.path().join("cgroup.freeze")).unwrap()
    }

    /// A leaf whose state cannot be read, so every freeze and every thaw
    /// fails at once: a directory where its events file goes opens, and
    /// refuses every read.
    fn unreadable() -> Self {
        let leaf = Self::new();
        fs::remove_file(leaf.path().join("cgroup.events")).unwrap();
        fs::create_dir(leaf.path().join("cgroup.events")).unwrap();
        leaf
    }
}

#[test]
fn a_tenant_freezes_and_thaws_its_leaf_through_the_leafs_freezer() {
    let leaf = Leaf::new();
    let tenant = leaf.tenant();
    let before = leaf.asked();

    leaf.settle(true);
    tenant.freeze().unwrap();
    let frozen = (leaf.asked(), tenant.held());
    leaf.settle(false);
    tenant.thaw().unwrap();

    assert_eq!(before, "");
    assert_eq!(frozen, ("1".to_owned(), true));
    assert_eq!((leaf.asked(), tenant.held()), ("0".to_owned(), false));
}

/// A freeze that did not settle may hold part of the leaf, so it is thawed
/// before the refusal goes back: a failed pause holds no tenant process.
#[test]
fn a_failed_freeze_is_thawed_before_it_is_refused() {
    let leaf = Leaf::new();
    let tenant = leaf.tenant();

    let refused = tenant.freeze().unwrap_err();

    assert_eq!(leaf.asked(), "0", "the thaw was asked after the freeze");
    assert!(!tenant.held(), "the thaw settled, so nothing is held");
    assert!(!refused.is_no_tenant_leaf());
    assert!(
        refused
            .wire_message()
            .starts_with("the tenant leaf could not be frozen"),
        "{}",
        refused.wire_message()
    );
    tenant.check().unwrap();
}

/// A frozen leaf, and one whose thaw failed, refuse to place a process, which
/// would stop before it execs: the leaf is held until a thaw succeeds.
#[test]
fn a_leaf_is_held_until_a_thaw_succeeds_and_places_nothing_meanwhile() {
    let leaf = Leaf::new();
    let tenant = leaf.tenant();
    let mut held = vec![tenant.held()];

    leaf.settle(true);
    tenant.freeze().unwrap();
    held.push(tenant.held());
    let frozen_check = tenant.check().unwrap_err();
    let unthawed = tenant.thaw().unwrap_err();
    held.push(tenant.held());
    let unthawed_check = tenant.check().unwrap_err();
    leaf.settle(false);
    tenant.thaw().unwrap();
    held.push(tenant.held());

    assert_eq!(held, [false, true, true, false]);
    for refused in [&frozen_check, &unthawed, &unthawed_check] {
        assert!(
            refused
                .wire_message()
                .starts_with("the tenant leaf could not be thawed"),
            "{}",
            refused.wire_message()
        );
    }
    tenant.check().unwrap();
}

/// A freeze that fails, whose thaw fails too, leaves the leaf held: some of
/// it may be stopped still, and the next thaw is what frees it.
#[test]
fn a_failed_freeze_whose_thaw_fails_too_leaves_the_leaf_held() {
    let leaf = Leaf::unreadable();
    let tenant = leaf.tenant();

    let refused = tenant.freeze().unwrap_err();

    assert!(
        refused
            .wire_message()
            .starts_with("the tenant leaf could not be frozen"),
        "{}",
        refused.wire_message()
    );
    assert_eq!(leaf.asked(), "0", "the thaw was asked all the same");
    assert!(tenant.held());
    tenant.check().unwrap_err();
}

/// A leaf is held from when its freeze is asked, before the freeze runs, so a
/// spawn that arrives between the two is placed nowhere.
#[test]
fn a_leaf_held_for_a_freeze_places_nothing_before_the_freeze_runs() {
    let leaf = Leaf::new();
    let tenant = leaf.tenant();

    tenant.hold_for_freeze();

    assert!(tenant.held());
    assert_eq!(leaf.asked(), "", "nothing was asked of the freezer yet");
    tenant.check().unwrap_err();
}

/// With no leaf there is nothing to freeze or to hold, and the refusal says
/// so, apart from a freeze that failed.
#[test]
fn an_agent_with_no_leaf_refuses_to_freeze_or_thaw_and_holds_nothing() {
    Inherit.hold_for_freeze();
    let frozen = Inherit.freeze().unwrap_err();
    let thawed = Inherit.thaw().unwrap_err();

    assert!(frozen.is_no_tenant_leaf());
    assert!(thawed.is_no_tenant_leaf());
    assert!(!Inherit.held());
}
