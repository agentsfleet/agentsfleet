//! The files a tenant process holds open or mapped, read from `/proc` while
//! the leaf is frozen.
//!
//! ```text
//!   /proc/<pid>/maps        each shared mapping of a file on the workspace's
//!                           file system: a write through it sends no event
//!   /proc/<pid>/fd/<n>      each regular file there: a write through one
//!                           opened under a name since removed is reported
//!                           under that name, and one queued for the kernel
//!                           to make later is not reported at all
//! ```
//!
//! Each is answered as a `/proc` link the kernel follows to the file itself,
//! whatever the tenant's own mounts call it.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use af_cgroup::{CGROUP_PROCS, PROC_PREFIX};
use procfs_core::process::{MMPermissions, MemoryMaps};
use procfs_core::{FromRead as _, ProcError};

use crate::error::Result;

/// Where the kernel lists processes.
const PROC: &str = "/proc";

/// A `/proc` link to each file on `device` that a process listed in `leaf`
/// (either a tenant `cgroup.procs` file or directory plus every `proc-*`
/// child sub-cgroup) holds open or mapped shared: one per inode.
pub(super) fn held(leaf: &Path, device: u64) -> Result<Vec<PathBuf>> {
    let mut inodes = BTreeSet::new();
    let mut links = Vec::new();
    for procs_file in procs_files(leaf)? {
        let Some(contents) = gone_is_none(fs::read_to_string(&procs_file))? else {
            continue;
        };
        for process in contents.lines() {
            let Some(task) = task(&Path::new(PROC).join(process))? else {
                continue;
            };
            let found = mapped(&task, device)?
                .into_iter()
                .chain(open(&task, device)?);
            for (inode, link) in found {
                if inodes.insert(inode) {
                    links.push(link);
                }
            }
        }
    }
    Ok(links)
}

/// Collects `cgroup.procs` under `leaf` and every `proc-*` child directory so
/// non-recursive cgroup v2 `cgroup.procs` files never miss isolated processes.
fn procs_files(leaf: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let parent = if leaf.is_dir() {
        files.push(leaf.join(CGROUP_PROCS));
        Some(leaf)
    } else {
        files.push(leaf.to_owned());
        leaf.parent()
    };
    if let Some(dir) = parent {
        for entry in gone_is_none(fs::read_dir(dir))?.into_iter().flatten() {
            let entry = entry?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(PROC_PREFIX))
            {
                let child = entry.path().join(CGROUP_PROCS);
                if child.exists() {
                    files.push(child);
                }
            }
        }
    }
    Ok(files)
}

/// The `/proc` directory of a thread of `process` that still has its
/// memory, the process's own first: a process whose first thread ended reads
/// as holding nothing there. None when the process is gone.
fn task(process: &Path) -> Result<Option<PathBuf>> {
    if has_memory(process)? {
        return Ok(Some(process.to_owned()));
    }
    for thread in gone_is_none(fs::read_dir(process.join("task")))?
        .into_iter()
        .flatten()
    {
        let thread = thread?.path();
        if has_memory(&thread)? {
            return Ok(Some(thread));
        }
    }
    Ok(None)
}

/// Whether the thread at `task` has memory mapped; one that is gone has
/// none.
fn has_memory(task: &Path) -> Result<bool> {
    let maps = gone_is_none(fs::read(task.join("maps")))?;
    Ok(maps.is_some_and(|maps| !maps.is_empty()))
}

/// `read`, with none for what a process that ended leaves: no entry, or no
/// such process. Any other failure stands, so a refused read is never taken
/// for a process that holds nothing.
fn gone_is_none<T>(read: io::Result<T>) -> Result<Option<T>> {
    match read {
        Ok(read) => Ok(Some(read)),
        Err(gone) if is_gone(&gone) => Ok(None),
        Err(failure) => Err(failure.into()),
    }
}

fn is_gone(failure: &io::Error) -> bool {
    failure.kind() == io::ErrorKind::NotFound || failure.raw_os_error() == Some(libc::ESRCH)
}

/// Each shared mapping `task` has of a file on `device`, by its inode: a
/// private mapping never writes its file.
fn mapped(task: &Path, device: u64) -> Result<Vec<(u64, PathBuf)>> {
    let maps = match MemoryMaps::from_file(task.join("maps")) {
        Ok(maps) => maps,
        Err(ProcError::NotFound(_)) => return Ok(Vec::new()),
        Err(ProcError::Io(gone, _)) if is_gone(&gone) => return Ok(Vec::new()),
        Err(failure) => return Err(io::Error::other(failure).into()),
    };
    let on_device = (
        i32::try_from(rustix::fs::major(device)).ok(),
        i32::try_from(rustix::fs::minor(device)).ok(),
    );
    Ok(maps
        .into_iter()
        .filter(|map| map.perms.contains(MMPermissions::SHARED) && map.inode != 0)
        .filter(|map| (Some(map.dev.0), Some(map.dev.1)) == on_device)
        .map(|map| {
            let (start, end) = map.address;
            let link = task.join("map_files").join(format!("{start:x}-{end:x}"));
            (map.inode, link)
        })
        .collect())
}

/// Each regular file on `device` that `task` holds open, by its inode.
fn open(task: &Path, device: u64) -> Result<Vec<(u64, PathBuf)>> {
    let mut open = Vec::new();
    for descriptor in gone_is_none(fs::read_dir(task.join("fd")))?
        .into_iter()
        .flatten()
    {
        let link = descriptor?.path();
        // Followed to the open file; one closed since is nobody's.
        let Some(found) = gone_is_none(fs::metadata(&link))? else {
            continue;
        };
        if found.is_file() && found.dev() == device {
            open.push((found.ino(), link));
        }
    }
    Ok(open)
}
