//! What a walk of the touched entries leaves of the snapshot it read
//! against: the entries it read anew and the paths that are gone, applied
//! when its quiesce commits, so no walk copies a snapshot it barely changes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::identity::{Kind, Seen, Tick};
use super::walk::Snapshot;

/// What a committed snapshot becomes once the walk that read against it
/// commits.
#[derive(Debug)]
pub(crate) struct Patch {
    pub(crate) tick: Tick,
    /// Each entry read that the snapshot holds otherwise, or not at all.
    pub(crate) upserts: BTreeMap<PathBuf, Seen>,
    /// Every path the snapshot holds that is gone.
    pub(crate) gone: BTreeSet<PathBuf>,
    pub(crate) racy: BTreeSet<PathBuf>,
}

impl Patch {
    /// Makes `snapshot` the one a walk of every entry would have kept.
    pub(crate) fn apply(self, snapshot: &mut Snapshot) {
        for path in &self.gone {
            snapshot.seen.remove(path);
        }
        snapshot.seen.extend(self.upserts);
        snapshot.tick = self.tick;
        snapshot.racy = self.racy;
    }

    /// The bytes of every regular file `before` holds once this is applied.
    pub(crate) fn file_bytes(&self, before: &Snapshot) -> u64 {
        let kept = before
            .seen
            .iter()
            .filter(|(path, _)| !self.gone.contains(*path) && !self.upserts.contains_key(*path))
            .map(|(_, seen)| seen);
        kept.chain(self.upserts.values())
            .filter(|seen| seen.kind == Kind::File)
            .fold(0, |sum, seen| sum.saturating_add(seen.identity.size))
    }
}
