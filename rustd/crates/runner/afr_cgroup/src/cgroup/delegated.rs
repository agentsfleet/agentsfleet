//! The cgroup a service manager delegated to this process: where every run's
//! cgroup is made.
//!
//! systemd's `Delegate=` with `DelegateSubgroup=` starts the runner in a leaf
//! of its own and hands it the service's cgroup to manage
//! (`deploy/baremetal/agentsfleet-runner.service`). cgroup v2 keeps processes
//! out of an inner node, so a run's cgroup is a sibling of that leaf, made
//! under its parent: the delegated root is the parent of the cgroup
//! `/proc/self/cgroup` names.

use std::fs;
use std::io::Write as _;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};

use afr_engine::REQUIRED_CONTROLLERS;
use afr_engine::error::refused;
use procfs_core::FromBufRead as _;
use procfs_core::ProcessCGroups;

use super::SUBTREE_CONTROL;
use crate::error::{Result, cgroup, cgroup_unreadable};

/// Where the kernel names the cgroups this process runs in.
pub const SELF_CGROUP_PATH: &str = "/proc/self/cgroup";
/// The mechanism a process outside any delegated cgroup lacks, as a refusal
/// names it.
pub const MECHANISM_DELEGATED_CGROUP: &str = "delegated_cgroup";
/// The unified (v2) hierarchy's number in `/proc/self/cgroup`, the only one
/// whose line carries no controller list.
const UNIFIED_HIERARCHY: u32 = 0;
/// Controllers the parent has made available to this delegated root.
const CONTROLLERS: &str = "cgroup.controllers";

/// Enables the run controllers only within the service's delegated root.
///
/// systemd makes them available but leaves activation to the delegatee.
/// `DelegateSubgroup=runner` keeps the service's processes out of this node;
/// a populated root is refused by the kernel, never repaired by moving tasks.
///
/// # Errors
/// A required controller is unavailable, the availability file cannot be read,
/// or activation is refused. The control file must already exist.
pub fn enable_controllers(root: &Path) -> Result<()> {
    let available =
        fs::read_to_string(root.join(CONTROLLERS)).map_err(cgroup_unreadable(CONTROLLERS))?;
    for controller in REQUIRED_CONTROLLERS {
        if !available.split_whitespace().any(|name| name == controller) {
            return Err(refused(controller).into());
        }
    }
    let enable = REQUIRED_CONTROLLERS
        .map(|controller| format!("+{controller}"))
        .join(" ");
    // Positive commands preserve other enabled controllers and are idempotent.
    fs::OpenOptions::new()
        .write(true)
        .open(root.join(SUBTREE_CONTROL))
        .and_then(|mut file| file.write_all(enable.as_bytes()))
        .map_err(cgroup(SUBTREE_CONTROL))
}

/// The cgroup delegated to this process, under the cgroup v2 mount `mount`,
/// read from `own`, the text of [`SELF_CGROUP_PATH`].
///
/// # Errors
/// `own` does not parse, names no unified-hierarchy cgroup, or names one at the
/// top of the tree, whose parent would be the whole host, or is not in the
/// service manager's expected `subgroup`.
pub fn delegated_root(own: impl BufRead, mount: &Path, subgroup: &str) -> Result<PathBuf> {
    let groups = ProcessCGroups::from_buf_read(own).map_err(io::Error::other)?;
    groups
        .0
        .into_iter()
        .find(|group| group.hierarchy == UNIFIED_HIERARCHY && group.controllers.is_empty())
        .filter(|group| {
            Path::new(&group.pathname)
                .file_name()
                .is_some_and(|name| name == subgroup)
        })
        .and_then(|unified| {
            Path::new(&unified.pathname)
                .parent()
                .and_then(|parent| parent.strip_prefix("/").ok())
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| mount.join(parent))
        })
        .ok_or_else(|| refused(MECHANISM_DELEGATED_CGROUP).into())
}

/// The controllers enabled in `root`'s subtree, as its control file lists
/// them: what a run's limits can be written through. A file that cannot be
/// read lists none.
#[must_use]
pub fn delegated_controllers(root: &Path) -> Vec<String> {
    let text = match fs::read_to_string(root.join(SUBTREE_CONTROL)) {
        Ok(text) => text,
        Err(missing) if missing.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
            let reason = error.to_string();
            let event = "cgroup_controllers_unreadable";
            tracing::warn!(error_code, reason, event);
            return Vec::new();
        }
    };
    text.split_whitespace().map(str::to_owned).collect()
}

#[cfg(test)]
#[path = "delegated_tests.rs"]
mod tests;
