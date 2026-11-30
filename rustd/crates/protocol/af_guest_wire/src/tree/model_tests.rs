//! A tenant's changes to a workspace, each made on disk and reported as the
//! guest's tracker reports it: the events the kernel sends for that change,
//! and nothing for a change it sends none for.
//!
//! ```text
//!   a name made, removed or moved   bound, by its path
//!   content or mode changed         by its path; by its inode too when it
//!                                   has other names
//!   a name removed or replaced      by its inode, when other names remain
//!   a directory removed whole       bound once, at its top: the events below
//!                                   name directories that are gone
//!   a write through a mapping       nothing, while the file is reported held
//! ```

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use proptest::prelude::*;

use crate::tree::Touched;

/// One change a tenant makes, by the workspace paths it names.
#[derive(Debug, Clone)]
pub(super) enum Change {
    /// Makes or rewrites a file with this many bytes.
    Write(PathBuf, usize),
    Append(PathBuf),
    Truncate(PathBuf, u64),
    Chmod(PathBuf, u32),
    Rename(PathBuf, PathBuf),
    Delete(PathBuf),
    MakeDirectories(PathBuf),
    RemoveAll(PathBuf),
    Link(PathBuf, PathBuf),
    Symlink(PathBuf),
    /// Maps a file, as a tenant that keeps it mapped across saves.
    Map(PathBuf),
    /// Writes through a mapping, which the kernel reports nothing for.
    MappedWrite(PathBuf),
    /// Drops a mapping, which the kernel reports as a close after writing.
    Unmap(PathBuf),
}

/// A path of one to three names out of three, so changes collide.
fn path() -> impl Strategy<Value = PathBuf> {
    prop::collection::vec(prop::sample::select(vec!["a", "b", "c"]), 1..=3)
        .prop_map(|names| names.iter().collect())
}

/// Any change, over colliding paths.
pub(super) fn change() -> impl Strategy<Value = Change> {
    let mode = prop::sample::select(vec![0o600_u32, 0o644, 0o700, 0o755]);
    prop_oneof![
        4 => (path(), 0..64_usize).prop_map(|(at, bytes)| Change::Write(at, bytes)),
        2 => path().prop_map(Change::Append),
        1 => (path(), 0..8_u64).prop_map(|(at, bytes)| Change::Truncate(at, bytes)),
        2 => (path(), mode).prop_map(|(at, mode)| Change::Chmod(at, mode)),
        3 => (path(), path()).prop_map(|(from, to)| Change::Rename(from, to)),
        2 => path().prop_map(Change::Delete),
        3 => path().prop_map(Change::MakeDirectories),
        2 => path().prop_map(Change::RemoveAll),
        2 => (path(), path()).prop_map(|(from, to)| Change::Link(from, to)),
        1 => path().prop_map(Change::Symlink),
        1 => path().prop_map(Change::Map),
        2 => path().prop_map(Change::MappedWrite),
        1 => path().prop_map(Change::Unmap),
    ]
}

/// The tenant's side of a workspace: where it is, and the inodes it holds
/// mapped.
#[derive(Debug)]
pub(super) struct Tenant {
    root: PathBuf,
    mapped: BTreeSet<u64>,
}

/// Opening without following a link, as the changes here open: a link's
/// target is another path, which the kernel would report instead.
const NO_FOLLOW: i32 = rustix::fs::OFlags::NOFOLLOW.bits().cast_signed();

impl Tenant {
    pub(super) fn of(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            mapped: BTreeSet::new(),
        }
    }

    /// Makes each of `changes`, and answers everything the tracker reports
    /// at the next walk: the events, then each file still mapped.
    pub(super) fn makes(&mut self, changes: &[Change]) -> Vec<Touched> {
        let mut touched: Vec<_> = changes
            .iter()
            .flat_map(|change| self.make(change))
            .collect();
        touched.extend(self.mapped.iter().map(|inode| Touched {
            path: None,
            inode: Some(*inode),
            bound: false,
            held: true,
        }));
        touched
    }

    /// Makes one change; what the kernel reports for it, nothing when it
    /// failed.
    fn make(&mut self, change: &Change) -> Vec<Touched> {
        let on_disk = |at: &Path| self.root.join(at);
        match change {
            Change::Write(at, bytes) => self.write(at, *bytes),
            Change::Append(at) => open(OpenOptions::new().append(true), &on_disk(at))
                .and_then(|mut file| file.write_all(b"+").ok())
                .map_or_else(Vec::new, |()| vec![self.content(at)]),
            Change::Truncate(at, bytes) => open(OpenOptions::new().write(true), &on_disk(at))
                .and_then(|file| file.set_len(*bytes).ok())
                .map_or_else(Vec::new, |()| vec![self.content(at)]),
            Change::Chmod(at, mode) => {
                // A directory stays one the walk can enter.
                let mode = mode | if on_disk(at).is_dir() { 0o700 } else { 0 };
                fs::set_permissions(on_disk(at), Permissions::from_mode(mode))
                    .map_or_else(|_refused| Vec::new(), |()| vec![self.content(at)])
            }
            Change::Rename(from, to) => self.rename(from, to),
            Change::Delete(at) => {
                let other = self.other_names(at);
                fs::remove_file(on_disk(at)).map_or_else(
                    |_refused| Vec::new(),
                    |()| std::iter::once(bound(at)).chain(other).collect(),
                )
            }
            Change::MakeDirectories(at) => {
                let mut made = Vec::new();
                for depth in 1..=at.components().count() {
                    let prefix: PathBuf = at.components().take(depth).collect();
                    if fs::create_dir(on_disk(&prefix)).is_ok() {
                        made.push(bound(&prefix));
                    }
                }
                made
            }
            Change::RemoveAll(at) => self.remove_all(at),
            Change::Link(from, to) => fs::hard_link(on_disk(from), on_disk(to)).map_or_else(
                |_refused| Vec::new(),
                |()| vec![bound(to), self.content(to)],
            ),
            Change::Symlink(at) => std::os::unix::fs::symlink("nowhere", on_disk(at))
                .map_or_else(|_refused| Vec::new(), |()| vec![bound(at)]),
            Change::Map(at) => {
                self.mapped.extend(self.file_inode(at));
                Vec::new()
            }
            Change::MappedWrite(at) => {
                if self
                    .file_inode(at)
                    .is_some_and(|inode| self.mapped.contains(&inode))
                {
                    let _written = open(OpenOptions::new().append(true), &on_disk(at))
                        .and_then(|mut file| file.write_all(b"m").ok());
                }
                Vec::new()
            }
            Change::Unmap(at) => {
                let unmapped = self
                    .file_inode(at)
                    .filter(|inode| self.mapped.remove(inode));
                unmapped.map_or_else(Vec::new, |_inode| vec![self.content(at)])
            }
        }
    }

    /// A file made or rewritten whole: its name bound when it is new, then
    /// its content.
    fn write(&self, at: &Path, bytes: usize) -> Vec<Touched> {
        let fresh = fs::symlink_metadata(self.root.join(at)).is_err();
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        let written = open(&options, &self.root.join(at))
            .and_then(|mut file| file.write_all(&vec![b'w'; bytes]).ok());
        let made = fresh.then(|| bound(at));
        written.map_or_else(Vec::new, |()| {
            made.into_iter().chain([self.content(at)]).collect()
        })
    }

    /// A move: both names rebound, and the inode of a file it replaced when
    /// that has other names. Moving a name onto another of the same file
    /// does nothing, and the kernel reports nothing.
    fn rename(&self, from: &Path, to: &Path) -> Vec<Touched> {
        let inode = |at: &Path| fs::symlink_metadata(self.root.join(at)).map(|found| found.ino());
        if inode(from).is_ok() && inode(from).ok() == inode(to).ok() {
            return Vec::new();
        }
        let replaced = self.other_names(to);
        fs::rename(self.root.join(from), self.root.join(to)).map_or_else(
            |_refused| Vec::new(),
            |()| {
                [bound(from), bound(to)]
                    .into_iter()
                    .chain(replaced)
                    .collect()
            },
        )
    }

    /// A directory removed with all below it: its own name rebound, and the
    /// inode of each file below that may have a name elsewhere.
    fn remove_all(&self, at: &Path) -> Vec<Touched> {
        let top = self.root.join(at);
        if !fs::symlink_metadata(&top).is_ok_and(|found| found.is_dir()) {
            return Vec::new();
        }
        let mut touched = vec![bound(at)];
        let mut pending = vec![at.to_owned()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(self.root.join(&directory)).unwrap() {
                let below = directory.join(entry.unwrap().file_name());
                if fs::symlink_metadata(self.root.join(&below))
                    .unwrap()
                    .is_dir()
                {
                    pending.push(below);
                } else {
                    touched.extend(self.other_names(&below));
                }
            }
        }
        fs::remove_dir_all(top).unwrap();
        touched
    }

    /// The inode of the regular file at `at`.
    fn file_inode(&self, at: &Path) -> Option<u64> {
        let found = fs::symlink_metadata(self.root.join(at)).ok()?;
        found.is_file().then(|| found.ino())
    }

    /// What the kernel reports for a change to `at`'s content or mode: its
    /// path, and its inode when it has other names.
    fn content(&self, at: &Path) -> Touched {
        Touched {
            inode: self.other_names(at).and_then(|other| other.inode),
            ..by_path(at)
        }
    }

    /// The inode of the file or link at `at`, reported alone, when it has
    /// other names: what a change to its link count sends.
    fn other_names(&self, at: &Path) -> Option<Touched> {
        let found = fs::symlink_metadata(self.root.join(at)).ok()?;
        (!found.is_dir() && found.nlink() > 1).then(|| Touched {
            path: None,
            inode: Some(found.ino()),
            bound: false,
            held: false,
        })
    }
}

/// Opens `at` with `options`, never through a link; none when refused.
fn open(options: &OpenOptions, at: &Path) -> Option<fs::File> {
    options.clone().custom_flags(NO_FOLLOW).open(at).ok()
}

/// `at` touched, by its path alone.
pub(super) fn by_path(at: &Path) -> Touched {
    Touched {
        path: Some(at.to_owned()),
        inode: None,
        bound: false,
        held: false,
    }
}

/// `at` made, removed or moved.
pub(super) fn bound(at: &Path) -> Touched {
    Touched {
        bound: true,
        ..by_path(at)
    }
}
