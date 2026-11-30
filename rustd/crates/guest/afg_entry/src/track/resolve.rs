//! From what an event or a `/proc` link names to what a walk reads again.
//!
//! ```text
//!   a directory's handle   its path now, or gone: what a removed directory
//!                          held is read through the directory above it
//!   an inode's handle      its link count, and a name of it
//!   named through its      the path, read by the walk; the inode too when
//!     directory            that name is no longer its name, or one of several
//!   named by inode alone   a name of it, when it is its only one; else the
//!                          inode, whose names the committed walk holds
//! ```
//!
//! What lies outside the workspace is dropped, unless its inode may have a
//! name inside: the scratch space shares the workspace's file system.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use af_guest_wire::tree::Touched;
use rustix::fs::CWD;

use super::Watch;
use super::event::{Event, ITSELF};
use super::handle::Handle;
use crate::error::Result;

/// The events that say a name was made, removed or moved.
const BOUND: u64 = libc::FAN_CREATE | libc::FAN_DELETE | libc::FAN_MOVED_FROM | libc::FAN_MOVED_TO;

/// An inode an event or a `/proc` link names, while it has a name.
#[derive(Debug)]
struct Object {
    inode: u64,
    links: u64,
    /// One of its names, as the kernel gives one: not always a live one.
    alias: PathBuf,
}

/// One drain's lookups, each directory's path found once.
#[derive(Debug)]
pub(super) struct Resolver<'a> {
    watch: &'a Watch,
    directories: HashMap<Handle, Option<PathBuf>>,
}

impl<'a> Resolver<'a> {
    pub(super) fn new(watch: &'a Watch) -> Self {
        Self {
            watch,
            directories: HashMap::new(),
        }
    }

    /// What `event` touched, when any of it may lie in the workspace.
    pub(super) fn touched(&mut self, event: &Event) -> Result<Option<Touched>> {
        let object = match &event.object {
            Some(handle) => self.object(handle)?,
            None => None,
        };
        let bound = event.mask & BOUND != 0;
        let Some((directory, name)) = &event.named else {
            return Ok(object.and_then(|object| self.by_inode(&object, bound, false)));
        };
        let at = self.directory(directory)?.map(|directory| {
            if name == OsStr::new(ITSELF) {
                directory.to_owned()
            } else {
                directory.join(name)
            }
        });
        let other = object.filter(|object| {
            let its_name = at.as_ref().is_some_and(|at| self.names(at, object.inode));
            object.links > 1 || !its_name
        });
        let touched = Touched {
            path: at.and_then(|at| self.watch.inside(&at)),
            inode: other.map(|object| object.inode),
            bound,
            held: false,
        };
        Ok((touched.path.is_some() || touched.inode.is_some()).then_some(touched))
    }

    /// The file `handle` names, which a tenant process holds open or mapped.
    pub(super) fn held(&self, handle: &Handle) -> Result<Option<Touched>> {
        Ok(self
            .object(handle)?
            .and_then(|object| self.by_inode(&object, false, true)))
    }

    /// `object`, known by its inode alone: its one name when the alias is
    /// that, else the inode.
    fn by_inode(&self, object: &Object, bound: bool, held: bool) -> Option<Touched> {
        let sole = object.links == 1 && self.names(&object.alias, object.inode);
        let touched = Touched {
            path: sole.then(|| self.watch.inside(&object.alias)).flatten(),
            inode: (!sole).then_some(object.inode),
            bound,
            held,
        };
        (touched.path.is_some() || touched.inode.is_some()).then_some(touched)
    }

    /// Where the directory `handle` names is now; none when it is removed.
    fn directory(&mut self, handle: &Handle) -> Result<Option<&Path>> {
        if !self.directories.contains_key(handle) {
            let found = self.object(handle)?.map(|directory| directory.alias);
            self.directories.insert(handle.clone(), found);
        }
        Ok(self.directories.get(handle).and_then(Option::as_deref))
    }

    /// The inode `handle` names; none once it has no name.
    fn object(&self, handle: &Handle) -> Result<Option<Object>> {
        let Some(opened) = handle.open(self.watch.disk.as_fd())? else {
            return Ok(None);
        };
        let opened = File::from(opened);
        let found = opened.metadata()?;
        if found.nlink() == 0 {
            return Ok(None);
        }
        Ok(Some(Object {
            inode: found.ino(),
            links: found.nlink(),
            alias: path_of(&opened)?,
        }))
    }

    /// Whether `at` names the inode `inode` on the watched file system.
    fn names(&self, at: &Path, inode: u64) -> bool {
        std::fs::symlink_metadata(at)
            .is_ok_and(|found| found.ino() == inode && found.dev() == self.watch.device)
    }
}

/// The path the kernel gives the open file `opened`.
pub(super) fn path_of(opened: &File) -> Result<PathBuf> {
    let link = format!("/proc/self/fd/{}", opened.as_raw_fd());
    let path = rustix::fs::readlinkat(CWD, link, Vec::new()).map_err(std::io::Error::from)?;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(
        path.into_bytes(),
    )))
}
