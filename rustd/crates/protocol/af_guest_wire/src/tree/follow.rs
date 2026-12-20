//! A walk that reads only what was touched since a committed snapshot, and
//! answers what a walk of every entry would.
//!
//! ```text
//!   a touched path             read again, and judged as the whole walk judges
//!   one whose name was rebound its directory read again; a directory there
//!                              before and now is read whole, since it may be
//!                              another one
//!   a new directory            one root, read whole
//!   a path that is gone        gone with everything the snapshot held below it
//!   an inode with other names  every name the snapshot holds for it read again
//!   an entry the tick rule     read again, as the whole walk reads it
//!     distrusts
//! ```
//!
//! Every other entry is taken as the snapshot holds it. That is sound only
//! while the tracker saw every change, so a touched path that does not fit
//! the snapshot ends the walk with nothing, and its caller reads the whole
//! workspace instead.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;
use std::path::{Path, PathBuf};

use cap_std::fs::Dir;

use super::identity::{self, Kind, Seen, Tick};
use super::patch::Patch;
use super::track::{Touch, Touches};
use super::walk::{Below, Snapshot, changed};
use crate::error::Result;

/// What a walk of the touched entries found against a snapshot.
#[derive(Debug)]
pub(crate) struct Followed {
    pub(crate) patch: Patch,
    /// What changed, none below another, in path order.
    pub(crate) roots: Vec<PathBuf>,
    /// What the snapshot held that is gone, none below another.
    pub(crate) removed: Vec<PathBuf>,
    /// The entries whose identity the walk read.
    pub(crate) entries: u64,
    pub(crate) changed_bytes: u64,
}

/// Reads what `touches` names, and what `before` distrusts, against
/// `before`; none when one of them does not fit `before`.
///
/// # Errors
/// A directory would not open or list, or an entry would not stat.
pub(crate) fn follow(
    dir: &Dir,
    before: &Snapshot,
    touches: &Touches,
    tick: Tick,
) -> Result<Option<Followed>> {
    let mut following = Following {
        dir,
        before,
        tick,
        opened: HashMap::new(),
        found: Below::default(),
        gone: BTreeSet::new(),
        settled: BTreeSet::new(),
        visited: BTreeSet::new(),
        inodes: BTreeSet::new(),
    };
    let mut paths = touched_paths(touches, &mut following.inodes);
    for racy in &before.racy {
        paths.entry(racy.clone()).or_insert(false);
    }
    let mut scanned = BTreeSet::new();
    loop {
        for (path, bound) in &paths {
            if !following.visit(path, *bound)? {
                return Ok(None);
            }
        }
        // Reading a name may show its inode has others, so names are looked
        // up until no inode is new.
        paths = following.named(&mut scanned);
        if paths.is_empty() {
            return Ok(Some(following.finish()));
        }
    }
}

/// Each touched path with whether its name was rebound, and the directory
/// of each rebound one, whose own stat fields moved with it; every touched
/// inode goes to `inodes`.
fn touched_paths(touches: &Touches, inodes: &mut BTreeSet<u64>) -> BTreeMap<PathBuf, bool> {
    let mut paths = BTreeMap::new();
    for (touch, mark) in &touches.kept {
        let path = match touch {
            Touch::Path(path) => path,
            Touch::Inode(inode) => {
                inodes.insert(*inode);
                continue;
            }
        };
        if path
            .to_str()
            .is_some_and(crate::uploads::is_uploads_relative_path)
        {
            continue;
        }
        *paths.entry(path.clone()).or_insert(false) |= mark.bound;
        if let Some(parent) = path.parent().filter(|_| mark.bound)
            && !parent.as_os_str().is_empty()
        {
            paths.entry(parent.to_owned()).or_insert(false);
        }
    }
    paths
}

/// One walk of the touched entries, under way.
struct Following<'a> {
    dir: &'a Dir,
    before: &'a Snapshot,
    tick: Tick,
    /// Each directory opened on the way to an entry; none where no
    /// directory is.
    opened: HashMap<PathBuf, Option<Dir>>,
    /// What was read: `seen` is what the snapshot holds otherwise.
    found: Below,
    gone: BTreeSet<PathBuf>,
    /// Paths with nothing below left to read: gone, no directory, or a
    /// directory read whole.
    settled: BTreeSet<PathBuf>,
    visited: BTreeSet<PathBuf>,
    /// Inodes whose every name is read again.
    inodes: BTreeSet<u64>,
}

impl Following<'_> {
    /// Reads `path` again and judges it; `false` when it does not fit the
    /// snapshot.
    fn visit(&mut self, path: &Path, bound: bool) -> Result<bool> {
        let below_settled = path
            .ancestors()
            .skip(1)
            .any(|above| self.settled.contains(above));
        if below_settled || !self.visited.insert(path.to_owned()) {
            return Ok(true);
        }
        let now = match (path.file_name(), path.parent()) {
            (Some(name), Some(parent)) if self.directory_now(parent) => match self.open(parent)? {
                Some(directory) => identity::found_at(directory, name)?,
                None => return Ok(false),
            },
            _unknown_directory => return Ok(false),
        };
        self.found.entries += 1;
        let was = self.before.seen.get(path).copied();
        match now {
            None => self.absent(path, was),
            Some(seen) if seen.kind == Kind::Directory => {
                return self.directory(path, bound, was, seen);
            }
            Some(seen) => self.leaf(path, was, seen),
        }
        Ok(true)
    }

    /// Whether `path` is a directory as far as the walk knows: the
    /// workspace itself, one read this walk, or one the snapshot holds.
    fn directory_now(&self, path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return true;
        }
        let known = self.found.seen.get(path).or_else(|| {
            self.before
                .seen
                .get(path)
                .filter(|_| !self.gone.contains(path))
        });
        known.is_some_and(|seen| seen.kind == Kind::Directory)
    }

    /// The directory `path`, opened through each directory above it and
    /// never through a link; none when no directory is there.
    fn open(&mut self, path: &Path) -> Result<Option<&Dir>> {
        if !self.opened.contains_key(path) {
            let opened = match (path.file_name(), path.parent()) {
                (Some(name), Some(parent)) => match self.open(parent)? {
                    Some(above) => identity::directory_below(above, name)?,
                    None => None,
                },
                _workspace => Some(self.dir.try_clone()?),
            };
            self.opened.insert(path.to_owned(), opened);
        }
        Ok(self.opened.get(path).and_then(Option::as_ref))
    }

    /// `path` is gone, or nothing a tree carries: so is all the snapshot
    /// held below it.
    fn absent(&mut self, path: &Path, was: Option<Seen>) {
        if let Some(was) = was {
            self.gone.insert(path.to_owned());
            self.forget_below(path);
            self.other_names(&was);
        }
        self.settled.insert(path.to_owned());
    }

    /// `path` is a file or a link: changed by the whole walk's rule.
    fn leaf(&mut self, path: &Path, was: Option<Seen>, seen: Seen) {
        let changed = changed(Some(self.before), path, &seen);
        self.found.judged(path, &seen, changed, changed, self.tick);
        if was.is_some_and(|was| was.kind == Kind::Directory) {
            self.forget_below(path);
        }
        if changed {
            self.other_names(&seen);
            if let Some(was) = was {
                self.other_names(&was);
            }
        }
        if was != Some(seen) {
            self.found.seen.insert(path.to_owned(), seen);
        }
        self.settled.insert(path.to_owned());
    }

    /// `path` is a directory. One that was none before is a root read whole;
    /// one whose name was rebound may be another directory, so it is read
    /// whole against the snapshot; any other only has its own fields kept.
    /// `false` when it is gone again before it is read.
    fn directory(
        &mut self,
        path: &Path,
        bound: bool,
        was: Option<Seen>,
        seen: Seen,
    ) -> Result<bool> {
        let stays = was.is_some_and(|was| was.kind == Kind::Directory);
        self.found.seen.insert(path.to_owned(), seen);
        if stays && !bound {
            return Ok(true);
        }
        self.found.judged(path, &seen, !stays, !stays, self.tick);
        let Some(directory) = self.open(path)? else {
            return Ok(false);
        };
        let directory = directory.try_clone()?;
        let (before, tick) = (self.before, self.tick);
        self.found
            .below(directory, path.to_owned(), !stays, Some(before), tick)?;
        let unread: Vec<_> = self
            .held_below(path)
            .filter(|held| !self.found.seen.contains_key(*held))
            .cloned()
            .collect();
        self.gone.extend(unread);
        self.settled.insert(path.to_owned());
        Ok(true)
    }

    /// Every path the snapshot holds below `path`: they follow it in path
    /// order, each starting with it.
    fn held_below<'b>(&'b self, path: &'b Path) -> impl Iterator<Item = &'b PathBuf> {
        self.before
            .seen
            .range::<Path, _>((Bound::Excluded(path), Bound::Unbounded))
            .map(|(held, _)| held)
            .take_while(move |held| held.starts_with(path))
    }

    fn forget_below(&mut self, path: &Path) {
        let below: Vec<_> = self.held_below(path).cloned().collect();
        self.gone.extend(below);
    }

    /// An entry with several names changed, so each other name did.
    fn other_names(&mut self, seen: &Seen) {
        if seen.kind != Kind::Directory && seen.links > 1 {
            self.inodes.insert(seen.identity.inode);
        }
    }

    /// Every name the snapshot holds for an inode not looked up yet, in O(1)
    /// per touched inode via [`Snapshot::by_inode`].
    fn named(&self, scanned: &mut BTreeSet<u64>) -> BTreeMap<PathBuf, bool> {
        let wanted: Vec<u64> = self.inodes.difference(scanned).copied().collect();
        if wanted.is_empty() {
            return BTreeMap::new();
        }
        scanned.extend(&wanted);
        let mut names = BTreeMap::new();
        for inode in wanted {
            if let Some(paths) = self.before.by_inode.get(&inode) {
                for path in paths {
                    names.insert(path.clone(), false);
                }
            }
        }
        names
    }

    fn finish(mut self) -> Followed {
        let now = |path: &Path| {
            path.as_os_str().is_empty()
                || self.found.seen.contains_key(path)
                || (self.before.seen.contains_key(path) && !self.gone.contains(path))
        };
        let removed = self
            .gone
            .iter()
            .filter(|path| path.parent().is_none_or(&now))
            .cloned()
            .collect();
        self.found.roots.sort();
        Followed {
            removed,
            roots: self.found.roots,
            entries: self.found.entries,
            changed_bytes: self.found.changed_bytes,
            patch: Patch {
                tick: self.tick,
                upserts: self.found.seen,
                gone: self.gone,
                racy: self.found.racy.into_iter().collect(),
            },
        }
    }
}

#[cfg(test)]
#[path = "follow_tests.rs"]
mod tests;
