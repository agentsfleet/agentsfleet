//! Tenant cgroup v2 leaf setup and per-process sub-cgroup root operations.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_cgroup::{
    CGROUP_EVENTS, Freezer, MEMORY_EVENTS, PIDS_EVENTS, PIDS_MAX, SUBTREE_CONTROL, SubCgroup,
    TENANT_LEAF,
};
use af_guest_wire::GUEST_USER;
use afg_agent::{RootOps, Tenant};
use rustix::fs::{Gid, Uid};

use crate::confine::FilesAs;
use crate::error::Result;

/// The controllers the tenant leaf needs: memory, for its `oom_kill` count,
/// and pids, for its process cap. The guest's root cgroup may hold the
/// guest agent beside it, as the root is exempt from cgroup v2's rule that an
/// inner node holds no process.
const TENANT_CONTROLLERS: &str = "+memory +pids";

/// Makes the tenant leaf under the cgroup v2 mount `root`, its memory
/// counted and its processes capped at `pids_max`, enables `+memory +pids` on
/// `tenant/cgroup.subtree_control` for per-process `proc-<id>` sub-cgroups
/// while leaving `tenant` owned by user 0, and answers it.
pub(super) fn leaf(root: &Path, pids_max: u32) -> Result<PathBuf> {
    fs::write(root.join(SUBTREE_CONTROL), TENANT_CONTROLLERS)?;
    let leaf = root.join(TENANT_LEAF);
    fs::create_dir(&leaf)?;
    fs::write(leaf.join(PIDS_MAX), pids_max.to_string())?;
    fs::write(leaf.join(SUBTREE_CONTROL), TENANT_CONTROLLERS)?;
    Ok(leaf)
}

/// Runs cgroup directory creation and removal as user 0 while the guest agent
/// acts on workspace files as `GUEST_USER`.
#[derive(Debug)]
struct AsRootCgroup;

impl RootOps for AsRootCgroup {
    fn create_subcgroup(&self, parent: &Path, name: &str) -> af_cgroup::Result<SubCgroup> {
        let (uid, gid) = GUEST_USER;
        let user = (Uid::from_raw(uid), Gid::from_raw(gid));
        FilesAs::root(user, || SubCgroup::create(parent, name))
    }

    fn remove_subcgroup(&self, sub: SubCgroup) -> af_cgroup::Result<()> {
        let (uid, gid) = GUEST_USER;
        let user = (Uid::from_raw(uid), Gid::from_raw(gid));
        FilesAs::root(user, || sub.remove())
    }
}

/// The tenant leaf `leaf`, its event files and freezer opened while the guest
/// agent still acts on files as user 0, with per-process sub-cgroup operations
/// wrapped via [`AsRootCgroup`].
pub(super) fn tenant(leaf: &Path) -> Result<Tenant> {
    let cgroup_events = fs::File::open(leaf.join(CGROUP_EVENTS))?;
    let events = fs::File::open(leaf.join(MEMORY_EVENTS))?;
    let pids_events = fs::File::open(leaf.join(PIDS_EVENTS))?;
    let freezer = Freezer::opened(leaf)?;
    Ok(Tenant::with_subcgroups(
        leaf.to_owned(),
        cgroup_events.into(),
        events.into(),
        pids_events.into(),
        freezer,
        Arc::new(AsRootCgroup),
    )?)
}

#[cfg(test)]
#[path = "subcgroup_tests.rs"]
mod subcgroup_tests;
