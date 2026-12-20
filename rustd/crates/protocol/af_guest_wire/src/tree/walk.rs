//! One walk of a workspace: every entry's identity, and what changed since a
//! snapshot an earlier walk kept.
//!
//! ```text
//!   absent from the snapshot, or another kind    changed (a directory: one root)
//!   a directory of the same kind                 unchanged; its entries walked
//!   a file or link, same identity, changed time  unchanged
//!     before the snapshot's tick
//!   anything else                                changed: read again
//! ```
//!
//! The tick rule is git's racy-clean rule. A write inside the clock tick the
//! snapshot was taken on can leave every stat field as the snapshot saw it,
//! so an entry whose change time is at or after that tick is read again
//! rather than trusted.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use cap_std::fs::Dir;

use super::identity::{self, Kind, Seen, Tick};
use crate::error::Result;

/// Every entry one walk found, and the tick it began on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) tick: Tick,
    pub(crate) seen: BTreeMap<PathBuf, Seen>,
    /// Non-directory paths indexed by inode so hardlink and inode-touch walks
    /// resolve in O(1) per inode instead of scanning the entire workspace tree.
    pub(crate) by_inode: HashMap<u64, BTreeSet<PathBuf>>,
    /// Exact byte total of regular files currently in `seen`, maintained in O(delta).
    pub(crate) total_file_bytes: u128,
    /// The files and links whose change time is at or after `tick`: the
    /// ones the tick rule has the next walk read again whatever they show,
    /// kept so a walk that reads only what was touched reads them too.
    pub(crate) racy: BTreeSet<PathBuf>,
}

impl Snapshot {
    /// The bytes of every regular file this snapshot holds, in O(1).
    pub(crate) fn file_bytes(&self) -> u64 {
        u64::try_from(self.total_file_bytes).unwrap_or(u64::MAX)
    }

    pub(crate) fn index_entry(
        by_inode: &mut HashMap<u64, BTreeSet<PathBuf>>,
        total_file_bytes: &mut u128,
        path: &Path,
        seen: Seen,
    ) {
        if seen.kind != Kind::Directory {
            by_inode
                .entry(seen.identity.inode)
                .or_default()
                .insert(path.to_path_buf());
        }
        if seen.kind == Kind::File {
            *total_file_bytes = total_file_bytes.saturating_add(u128::from(seen.identity.size));
        }
    }

    pub(crate) fn unindex_entry(&mut self, path: &Path, old: Seen) {
        if old.kind != Kind::Directory
            && let Some(paths) = self.by_inode.get_mut(&old.identity.inode)
        {
            paths.remove(path);
            if paths.is_empty() {
                self.by_inode.remove(&old.identity.inode);
            }
        }
        if old.kind == Kind::File {
            self.total_file_bytes = self
                .total_file_bytes
                .saturating_sub(u128::from(old.identity.size));
        }
    }
}

/// What a walk found against an earlier snapshot.
#[derive(Debug)]
pub(crate) struct Walked {
    /// This walk's snapshot, for a later walk to read against.
    pub(crate) snapshot: Snapshot,
    /// What changed, none below another, in path order: each is read whole.
    pub(crate) roots: Vec<PathBuf>,
    /// What the earlier snapshot held that is gone, none below another.
    pub(crate) removed: Vec<PathBuf>,
    /// The entries whose identity the walk read.
    pub(crate) entries: u64,
    /// The bytes of the changed regular files, below a changed root too.
    pub(crate) changed_bytes: u64,
}

/// What reading directories found, across every one read so far.
#[derive(Debug, Default)]
pub(crate) struct Below {
    /// Each entry read, by its path.
    pub(crate) seen: BTreeMap<PathBuf, Seen>,
    /// What changed, none below another.
    pub(crate) roots: Vec<PathBuf>,
    /// The files and links read whose change time is at or after the tick.
    pub(crate) racy: Vec<PathBuf>,
    /// The entries whose identity was read.
    pub(crate) entries: u64,
    /// The bytes of the changed regular files.
    pub(crate) changed_bytes: u64,
}

/// One directory still to walk: its handle, its path, and whether it lies
/// inside a root already read whole.
type Pending = (Dir, PathBuf, bool);

/// Walks `dir` from `tick`, judging each entry against `before`; with none,
/// everything is changed.
///
/// # Errors
/// A directory would not open or list, or an entry would not stat.
pub(crate) fn walk_at(dir: &Dir, before: Option<&Snapshot>, tick: Tick) -> Result<Walked> {
    let mut found = Below::default();
    found.below(dir.try_clone()?, PathBuf::new(), false, before, tick)?;
    if before.is_some() {
        // Listing order is the file system's; path order is one a walk that
        // reads only what was touched gives too.
        found.roots.sort();
    }
    let mut by_inode: HashMap<u64, BTreeSet<PathBuf>> = HashMap::new();
    let mut total_file_bytes = 0_u128;
    for (path, &seen) in &found.seen {
        Snapshot::index_entry(&mut by_inode, &mut total_file_bytes, path, seen);
    }
    let snapshot = Snapshot {
        tick,
        seen: found.seen,
        by_inode,
        total_file_bytes,
        racy: found.racy.into_iter().collect(),
    };
    Ok(Walked {
        removed: before.map_or_else(Vec::new, |before| removed(before, &snapshot)),
        snapshot,
        roots: found.roots,
        entries: found.entries,
        changed_bytes: found.changed_bytes,
    })
}

impl Below {
    /// Reads every entry below the directory `dir` at `at`, judging each
    /// against `before` unless `inside_root` says the whole of it changed.
    ///
    /// # Errors
    /// A directory would not open or list, or an entry would not stat.
    pub(crate) fn below(
        &mut self,
        dir: Dir,
        at: PathBuf,
        inside_root: bool,
        before: Option<&Snapshot>,
        tick: Tick,
    ) -> Result<()> {
        let mut pending: Vec<Pending> = vec![(dir, at, inside_root)];
        while let Some((directory, at, inside_root)) = pending.pop() {
            for listed in directory.entries()? {
                let name = listed?.file_name();
                let path = at.join(&name);
                if path
                    .to_str()
                    .is_some_and(crate::uploads::is_uploads_relative_path)
                {
                    continue;
                }
                self.entries += 1;
                let Some(seen) = identity::seen_at(&directory, &name)? else {
                    continue;
                };
                let changed = inside_root || changed(before, &path, &seen);
                self.judged(&path, &seen, changed && !inside_root, changed, tick);
                if seen.kind == Kind::Directory {
                    let below = identity::directory_at(&directory, &name)?;
                    pending.push((below, path.clone(), changed));
                }
                self.seen.insert(path, seen);
            }
        }
        Ok(())
    }

    /// Counts `path`, read as `seen`: a root when `root`, its bytes when it
    /// is a `changed` file, and racy when its change time reaches `tick`.
    pub(crate) fn judged(
        &mut self,
        path: &Path,
        seen: &Seen,
        root: bool,
        changed: bool,
        tick: Tick,
    ) {
        if root {
            self.roots.push(path.to_owned());
        }
        if changed && seen.kind == Kind::File {
            self.changed_bytes = self.changed_bytes.saturating_add(seen.identity.size);
        }
        if seen.kind != Kind::Directory && seen.identity.changed >= tick {
            self.racy.push(path.to_owned());
        }
    }
}

/// Whether `path`, found as `seen`, changed since `before`.
pub(crate) fn changed(before: Option<&Snapshot>, path: &Path, seen: &Seen) -> bool {
    let Some(before) = before else {
        return true;
    };
    match before.seen.get(path) {
        None => true,
        Some(was) if was.kind != seen.kind => true,
        Some(_) if seen.kind == Kind::Directory => false,
        Some(was) => was.identity != seen.identity || seen.identity.changed >= before.tick,
    }
}

/// What `before` held that `now` does not, none below another: an entry
/// whose directory is gone too goes with it.
fn removed(before: &Snapshot, now: &Snapshot) -> Vec<PathBuf> {
    before
        .seen
        .keys()
        .filter(|path| !now.seen.contains_key(*path))
        .filter(|path| {
            path.parent()
                .is_none_or(|parent| parent.as_os_str().is_empty() || now.seen.contains_key(parent))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod tests;
