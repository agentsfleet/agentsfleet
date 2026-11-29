//! The guest's `/run`: a `tmpfs` only the guest agent writes.
//!
//! The guest agent, as user 0, stages the hosts and resolver files a plan
//! names there. A tenant process reads them and makes no file beside them: a
//! `tmpfs` mounted with no mode is world-writable, and a file made there after
//! a save would outlive a restore, since a renewal empties only the workspace,
//! `/tmp` and `/dev/shm`.

use std::ffi::CStr;
use std::fs;
use std::io;
use std::path::Path;

use rustix::mount::{MountFlags, mount};

/// The mode of `/run`'s root: user 0 writes, everyone reads.
const DATA: &CStr = c"mode=0755";

/// Makes `target` and mounts a `tmpfs` on it that user 0 alone writes.
///
/// # Errors
/// The directory could not be made or the mount was refused.
pub(super) fn mount_run(target: &Path) -> io::Result<()> {
    fs::create_dir_all(target)?;
    let flags = MountFlags::NOSUID | MountFlags::NODEV | MountFlags::NOEXEC;
    mount("tmpfs", target, "tmpfs", flags, Some(DATA)).map_err(io::Error::from)
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
