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
    /// Makes `snapshot` the one a walk of every entry would have kept,
    /// maintaining its inode index and regular-file byte total in O(delta).
    pub(crate) fn apply(self, snapshot: &mut Snapshot) {
        for path in &self.gone {
            if let Some(old) = snapshot.seen.remove(path) {
                snapshot.unindex_entry(path, old);
            }
        }
        for (path, seen) in self.upserts {
            if let Some(old) = snapshot.seen.insert(path.clone(), seen) {
                snapshot.unindex_entry(&path, old);
            }
            Snapshot::index_entry(
                &mut snapshot.by_inode,
                &mut snapshot.total_file_bytes,
                &path,
                seen,
            );
        }
        snapshot.tick = self.tick;
        snapshot.racy = self.racy;
    }

    /// The bytes of every regular file `before` holds once this is applied,
    /// computed in O(|gone| + |upserts|) rather than scanning `before`.
    pub(crate) fn file_bytes(&self, before: &Snapshot) -> u64 {
        let mut total = before.total_file_bytes;
        for path in &self.gone {
            if let Some(old) = before.seen.get(path)
                && old.kind == Kind::File
            {
                total = total.saturating_sub(u128::from(old.identity.size));
            }
        }
        for (path, seen) in &self.upserts {
            if !self.gone.contains(path)
                && let Some(old) = before.seen.get(path)
                && old.kind == Kind::File
            {
                total = total.saturating_sub(u128::from(old.identity.size));
            }
            if seen.kind == Kind::File {
                total = total.saturating_add(u128::from(seen.identity.size));
            }
        }
        u64::try_from(total).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::identity::Identity;

    fn file(inode: u64, size: u64) -> Seen {
        Seen {
            kind: Kind::File,
            links: 1,
            identity: Identity {
                device: 1,
                inode,
                mode: 0o644,
                size,
                modified: (1, 0),
                changed: (1, 0),
            },
        }
    }

    #[test]
    fn patch_updates_file_bytes_and_snapshot_on_delete_and_overwrite() {
        let mut snap = Snapshot {
            tick: (0, 0),
            seen: BTreeMap::new(),
            by_inode: std::collections::HashMap::new(),
            total_file_bytes: 0,
            racy: BTreeSet::new(),
        };
        let a = PathBuf::from("a.txt");
        let b = PathBuf::from("b.txt");
        let dir = PathBuf::from("sub");
        let absent = PathBuf::from("missing.txt");
        let dir_seen = Seen {
            kind: Kind::Directory,
            ..file(3, 0)
        };
        let initial = Patch {
            tick: (0, 0),
            upserts: BTreeMap::from([
                (a.clone(), file(1, 100)),
                (b.clone(), file(2, 200)),
                (dir.clone(), dir_seen),
            ]),
            gone: BTreeSet::new(),
            racy: BTreeSet::new(),
        };
        assert_eq!(initial.file_bytes(&snap), 300);
        initial.apply(&mut snap);
        assert_eq!(snap.total_file_bytes, 300);

        let delta = Patch {
            tick: (0, 0),
            upserts: BTreeMap::from([(b, file(2, 250))]),
            gone: BTreeSet::from([a, dir, absent]),
            racy: BTreeSet::new(),
        };
        assert_eq!(delta.file_bytes(&snap), 250);
        delta.apply(&mut snap);
        assert_eq!(snap.total_file_bytes, 250);
        assert_eq!(snap.seen.len(), 1);
    }
}
