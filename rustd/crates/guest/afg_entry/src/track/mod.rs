//! What tenant code touched on the workspace's file system since the last
//! save, read from the kernel in place of a walk of every entry.
//!
//! ```text
//!   guest agent, before any tenant process
//!     fanotify group, marking the workspace's whole file system:
//!       content written or cut, attributes set, a file closed after
//!       writing; a name made, removed or moved, a directory's too
//!   at a save, the tenant leaf frozen and the workspace written back
//!     each file a tenant process holds open or mapped   read again now and
//!                                                       at the next save
//!     the group's queue read until empty                each event's path
//!     the queue overflowed, or a read or lookup failed  every entry is read
//! ```
//!
//! The mark is on the file system because a tenant process reaches the
//! workspace through a mount of its own, which a mark on this one would
//! miss. Events report handles, so each is opened through the file system's
//! root mount for the path it has now. The kernel holds at most
//! `fs.fanotify.max_queued_events` events for the group; past that it says
//! it dropped some, and the save reads every entry.

mod event;
mod handle;
mod held;
mod resolve;

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd as _, AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use af_guest_wire::tree::{Tracked, Tracker, Whole};
use rustix::io::Errno;

use self::event::{Event, events};
use self::handle::Handle;
use self::resolve::{Resolver, path_of};
use crate::error::{Error, Result};

/// What the group is told of: every way an entry's content, attributes or
/// names change, for directories too.
const WATCHED: u64 = libc::FAN_MODIFY
    | libc::FAN_ATTRIB
    | libc::FAN_CLOSE_WRITE
    | libc::FAN_CREATE
    | libc::FAN_DELETE
    | libc::FAN_MOVED_FROM
    | libc::FAN_MOVED_TO
    | libc::FAN_ONDIR;
/// Events name the directory, the name in it and the entry's own inode, by
/// handle, and a read with none queued returns at once.
const REPORTING: libc::c_uint = libc::FAN_CLASS_NOTIF
    | libc::FAN_CLOEXEC
    | libc::FAN_NONBLOCK
    | libc::FAN_REPORT_DFID_NAME
    | libc::FAN_REPORT_FID;
/// One read's buffer. The queue is read until it is empty, so this bounds
/// how many events a call returns and never how many a save reads.
const READ_BYTES: usize = 64 << 10;
/// The tracker could not say what was touched.
const EVENT_TRACK_FAILED: &str = "agent_track_failed";

/// The kernel's record of what was touched on one file system, and the
/// tenant leaf whose processes may hold its files.
#[derive(Debug)]
pub struct Watch {
    /// The fanotify group marking the file system.
    group: OwnedFd,
    /// The file system's root mount, which every handle is opened through.
    disk: File,
    /// The workspace, as a path through `disk` names it.
    workspace: PathBuf,
    /// The file system, as a stat names it.
    device: u64,
    /// The tenant leaf's `cgroup.procs`, when there is a leaf.
    leaf: Option<PathBuf>,
}

impl Watch {
    /// Starts recording what is touched on the file system mounted at
    /// `disk`, to report what lies in `workspace`, a directory on it; with
    /// `leaf`, a cgroup's `cgroup.procs`, each file its processes hold open
    /// or mapped is reported at every drain.
    ///
    /// # Errors
    /// The kernel refused the group or its mark, which need user 0's
    /// capabilities, or `workspace` is not a directory under `disk`.
    pub fn over(disk: &Path, workspace: &Path, leaf: Option<&Path>) -> Result<Self> {
        let disk = File::open(disk)?;
        let found = std::fs::metadata(workspace)?;
        let link =
            std::ffi::CString::new(workspace.as_os_str().as_bytes()).map_err(io::Error::other)?;
        let opened = Handle::of(&link)?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?
            .open(disk.as_fd())?
            .map(File::from)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        // SAFETY: the call takes two integers and touches no memory.
        let group = unsafe {
            libc::fanotify_init(
                REPORTING,
                (libc::O_RDONLY | libc::O_CLOEXEC).cast_unsigned(),
            )
        };
        if group < 0 {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: the call just returned this descriptor, which nothing
        // else owns.
        let group = unsafe { OwnedFd::from_raw_fd(group) };
        // SAFETY: both descriptors are open, and a null path marks the
        // directory descriptor itself.
        let marked = unsafe {
            libc::fanotify_mark(
                group.as_raw_fd(),
                libc::FAN_MARK_ADD | libc::FAN_MARK_FILESYSTEM,
                WATCHED,
                disk.as_raw_fd(),
                std::ptr::null(),
            )
        };
        if marked != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self {
            group,
            workspace: path_of(&opened)?,
            device: std::os::unix::fs::MetadataExt::dev(&found),
            leaf: leaf.map(Path::to_owned),
            disk,
        })
    }

    /// `at`, a path through the disk's mount, relative to the workspace;
    /// none when it is the workspace itself or outside it.
    fn inside(&self, at: &Path) -> Option<PathBuf> {
        let inside = at.strip_prefix(&self.workspace).ok()?;
        (!inside.as_os_str().is_empty()).then(|| inside.to_owned())
    }

    /// Everything held and everything queued, or that the queue overflowed.
    fn drained(&self) -> Result<Tracked> {
        let mut resolver = Resolver::new(self);
        let mut touched = Vec::new();
        if let Some(leaf) = &self.leaf {
            for link in held::held(leaf, self.device)? {
                // A process ended since its files were listed holds none.
                if let Some(handle) = Handle::of(&link)? {
                    touched.extend(resolver.held(&handle)?);
                }
            }
        }
        let Some(queued) = self.queued()? else {
            return Ok(Tracked::Lost(Whole::Overflowed));
        };
        for event in &queued {
            touched.extend(resolver.touched(event)?);
        }
        Ok(Tracked::Touched(touched))
    }

    /// Reads the queue until it is empty: each distinct event once, or none
    /// when the kernel dropped some.
    fn queued(&self) -> Result<Option<Vec<Event>>> {
        let mut buffer = vec![0_u8; READ_BYTES];
        let mut distinct = HashMap::new();
        let mut overflowed = false;
        loop {
            let read = match rustix::io::read(&self.group, buffer.as_mut_slice()) {
                Ok(read) => read,
                Err(Errno::AGAIN) => break,
                Err(failure) => return Err(io::Error::from(failure).into()),
            };
            let read = buffer.get(..read).and_then(events);
            for event in read.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))? {
                overflowed |= event.mask & libc::FAN_Q_OVERFLOW != 0;
                *distinct.entry((event.named, event.object)).or_insert(0) |= event.mask;
            }
        }
        let events = distinct.into_iter().map(|((named, object), mask)| Event {
            mask,
            named,
            object,
        });
        Ok((!overflowed).then(|| events.collect()))
    }
}

impl Tracker for Watch {
    fn touched(&self) -> Tracked {
        self.drained().unwrap_or_else(|failure: Error| {
            let (error_code, reason) = (failure.code().as_str(), failure.told());
            let event = EVENT_TRACK_FAILED;
            tracing::warn!(error_code, reason, event);
            Tracked::Lost(Whole::TrackerFailed)
        })
    }
}

#[cfg(test)]
mod tests;
