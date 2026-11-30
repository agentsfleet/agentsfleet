//! The identities a save's quiesces keep, so the next quiesce reads only what changed.
//!
//! ```text
//!   walk(parent) ─► quiesce n, its snapshot pending
//!   release(n, Some(generation))   n's snapshot becomes the committed one,
//!                                  labelled by the generation it published
//!   release(n, None)               n's snapshot is dropped
//!   walk(parent) reads against the committed snapshot only when its label
//!   is `parent`; any other walk reads the whole workspace
//!   walk_tracked(parent, tracker) answers as walk(parent) does, having
//!   read only the entries the tracker says were touched since the committed
//!   snapshot; it reads every entry, and says why, when that cannot be
//!   trusted
//! ```
//!
//! The record is a hint a restore never trusts: it says which entries to
//! read again, never what a generation holds. One lost to a reconnect or a
//! reboot costs one walk that reads everything. A tracked walk keeps what it
//! read as a patch on the committed snapshot, applied when its quiesce commits,
//! so a save of a few changed files copies no record of every entry.

use std::collections::HashMap;
use std::path::PathBuf;

use cap_std::fs::Dir;

use super::CURRENT_DIRECTORY;
use super::follow::follow;
use super::identity::{self, Tick};
use super::patch::Patch;
use super::track::{Touches, Tracked, Tracker, Untracked, Whole};
use super::walk::{Snapshot, walk_at};
use crate::error::{self, Result};
use crate::protocol::transfer_chunk_bytes;

/// Why a release was refused.
const DETAIL_NO_QUIESCE: &str = "no quiesce with that number";

/// The committed quiesce's snapshot and every open quiesce's.
#[derive(Debug, Default)]
pub struct Quiesces {
    /// The last committed quiesce's snapshot, by the generation it published.
    pub(crate) committed: Option<(String, Snapshot)>,
    /// What each open quiesce's walk keeps, by its number.
    pending: HashMap<u64, Kept>,
    next: u64,
    /// What was touched since the committed quiesce's walk.
    touches: Touches,
}

/// What an open quiesce's walk keeps for its commit.
#[derive(Debug)]
enum Kept {
    /// Every entry: the walk read them all.
    Whole(Snapshot),
    /// What the walk read, against the snapshot `base`'s generation
    /// committed.
    Patch { base: String, patch: Patch },
}

/// One quiesce's walk: what its export carries and what its answer says.
#[derive(Debug)]
pub struct QuiesceWalk {
    /// The number its release names it by.
    pub quiesce: u64,
    /// Whether `roots` and `removed` are only what changed since the parent.
    pub delta: bool,
    /// The paths to pack, each with what is below it: `.` for the whole.
    pub roots: Vec<PathBuf>,
    /// What the parent held that is gone, none below another.
    pub removed: Vec<String>,
    /// The entries whose identity the walk read.
    pub entries: u64,
    /// The bytes of the regular files the roots carry.
    pub changed_bytes: u64,
    /// Why the walk read every entry; none when it read only what was
    /// touched since the parent.
    pub whole: Option<Whole>,
}

/// What one walk found, whichever way it read.
struct Found {
    kept: Kept,
    roots: Vec<PathBuf>,
    removed: Option<Vec<PathBuf>>,
    entries: u64,
    changed_bytes: u64,
    whole: Option<Whole>,
}

impl Quiesces {
    /// Walks `dir` for a new quiesce against `parent`, reading every entry and
    /// exporting only what changed when the committed snapshot is
    /// `parent`'s; the answer travels in one frame of `frame_bytes`.
    ///
    /// # Errors
    /// The workspace could not be written back or read; no quiesce is kept.
    pub fn walk(
        &mut self,
        dir: &Dir,
        parent: Option<&str>,
        frame_bytes: usize,
    ) -> Result<QuiesceWalk> {
        self.walk_tracked(dir, parent, frame_bytes, &Untracked)
    }

    /// [`Quiesces::walk`], reading only what `tracker` says was touched since
    /// the committed snapshot, when that snapshot is `parent`'s and the
    /// tracker lost nothing; the answer says when it read every entry
    /// instead, and why.
    ///
    /// # Errors
    /// As [`Quiesces::walk`].
    pub fn walk_tracked(
        &mut self,
        dir: &Dir,
        parent: Option<&str>,
        frame_bytes: usize,
        tracker: &dyn Tracker,
    ) -> Result<QuiesceWalk> {
        written_back(dir)?;
        // Drained after the write-back and before the first stat, so what
        // is touched from here on is the next walk's to read.
        let drained = tracker.touched();
        self.walk_at(dir, parent, frame_bytes, drained, identity::tick())
    }

    /// The walk itself, begun on `tick` with `drained` from the tracker.
    pub(crate) fn walk_at(
        &mut self,
        dir: &Dir,
        parent: Option<&str>,
        frame_bytes: usize,
        drained: Tracked,
        tick: Tick,
    ) -> Result<QuiesceWalk> {
        let quiesce = self.next;
        self.touches.take(quiesce, drained);
        let found = self.found(dir, parent, tick)?;
        let removed = found.removed.and_then(|gone| listed(&gone, frame_bytes));
        let delta = removed.is_some();
        let changed_bytes = if delta {
            found.changed_bytes
        } else {
            self.file_bytes(&found.kept)
        };
        self.next += 1;
        self.pending.insert(quiesce, found.kept);
        Ok(QuiesceWalk {
            quiesce,
            delta,
            roots: if delta {
                found.roots
            } else {
                vec![PathBuf::from(CURRENT_DIRECTORY)]
            },
            removed: removed.unwrap_or_default(),
            entries: found.entries,
            changed_bytes,
            whole: found.whole,
        })
    }

    /// The bytes of every regular file the workspace holds, as `kept` has
    /// it: what an export of everything carries.
    fn file_bytes(&self, kept: &Kept) -> u64 {
        match kept {
            Kept::Whole(snapshot) => snapshot.file_bytes(),
            // A patch is read against the committed snapshot, which this
            // walk found in place and nothing has replaced since.
            Kept::Patch { patch, .. } => self
                .committed
                .as_ref()
                .map_or(0, |(_, before)| patch.file_bytes(before)),
        }
    }

    /// Reads what changed since `parent`'s snapshot: only what was touched
    /// when that can be trusted, and every entry when it cannot.
    fn found(&self, dir: &Dir, parent: Option<&str>, tick: Tick) -> Result<Found> {
        let before = self
            .committed
            .as_ref()
            .filter(|(label, _)| Some(label.as_str()) == parent);
        let why = match (self.touches.lost(), before) {
            (Some(lost), _) => lost,
            (None, None) => Whole::NoRecord,
            (None, Some((_, snapshot))) if tick < snapshot.tick => Whole::ClockBack,
            (None, Some((label, snapshot))) => match follow(dir, snapshot, &self.touches, tick)? {
                Some(followed) => {
                    return Ok(Found {
                        kept: Kept::Patch {
                            base: label.clone(),
                            patch: followed.patch,
                        },
                        roots: followed.roots,
                        removed: Some(followed.removed),
                        entries: followed.entries,
                        changed_bytes: followed.changed_bytes,
                        whole: None,
                    });
                }
                None => Whole::Inconsistent,
            },
        };
        let walked = walk_at(dir, before.map(|(_, snapshot)| snapshot), tick)?;
        Ok(Found {
            kept: Kept::Whole(walked.snapshot),
            roots: walked.roots,
            removed: before.map(|_| walked.removed),
            entries: walked.entries,
            changed_bytes: walked.changed_bytes,
            whole: Some(why),
        })
    }

    /// Ends `quiesce`: with `generation`, its snapshot is what a walk against
    /// `generation` reads against; with none, the committed one stays.
    ///
    /// # Errors
    /// No open quiesce has that number.
    pub fn release(&mut self, quiesce: u64, generation: Option<&str>) -> Result<()> {
        let kept = self
            .pending
            .remove(&quiesce)
            .ok_or_else(|| error::invalid_params(DETAIL_NO_QUIESCE))?;
        if let Some(generation) = generation {
            let snapshot = match kept {
                Kept::Whole(snapshot) => Some(snapshot),
                // A patch fits only the snapshot it was read against; with
                // another committed since, no snapshot is this quiesce's.
                Kept::Patch { base, patch } => self
                    .committed
                    .take()
                    .filter(|(label, _)| *label == base)
                    .map(|(_, mut snapshot)| {
                        patch.apply(&mut snapshot);
                        snapshot
                    }),
            };
            self.committed = snapshot.map(|snapshot| (generation.to_owned(), snapshot));
            self.touches.commit(quiesce, self.next);
        }
        Ok(())
    }

    /// The tenant's environment was ended and built again: until a quiesce
    /// walked from now on commits, every walk reads every entry.
    pub fn renewed(&mut self) {
        self.touches.lose(self.next, Whole::Renewed);
    }
}

impl Snapshot {
    /// The bytes of every regular file it saw.
    fn file_bytes(&self) -> u64 {
        self.seen
            .values()
            .filter(|seen| seen.kind == identity::Kind::File)
            .fold(0, |sum, seen| sum.saturating_add(seen.identity.size))
    }
}

/// Writes back the dirty pages of the filesystem `dir` lies on, before the
/// walk reads a stat field. A page a tenant wrote through a shared mapping
/// stays writable while it is dirty, so a second write to it takes no fault
/// and moves no file time, and the walk would trust the file. Writing it back
/// write-protects the page: the next write through the mapping faults and
/// moves the file's times, which the next walk reads.
///
/// A directory's handle may only name it (`O_PATH`), and not every kernel
/// writes a file system back through such a handle: Linux 6.12 answers that
/// the handle is bad. So the directory is opened for reading first, through
/// the handle, which every kernel takes.
#[cfg(target_os = "linux")]
fn written_back(dir: &Dir) -> std::io::Result<()> {
    use rustix::fs::{Mode, OFlags};

    let readable = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let opened = rustix::fs::openat(dir, ".", readable, Mode::empty())?;
    Ok(rustix::fs::syncfs(opened)?)
}

/// The guest agent runs on Linux alone; elsewhere a walk serves tests, which
/// map no file.
#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Linux build's write-back can fail"
)]
const fn written_back(_dir: &Dir) -> std::io::Result<()> {
    Ok(())
}

/// `removed` as the answer lists it, or none when it cannot: a name that is
/// not UTF-8 has no place in it, and the list must fit the chunk a frame of
/// `frame_bytes` carries beside its envelope. Either way the walk reads the
/// whole workspace instead.
fn listed(removed: &[PathBuf], frame_bytes: usize) -> Option<Vec<String>> {
    let listed = removed
        .iter()
        .map(|path| path.to_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let encoded = serde_json::to_vec(&listed).ok()?;
    (encoded.len() <= transfer_chunk_bytes(frame_bytes)).then_some(listed)
}

#[cfg(test)]
#[path = "equivalence_tests.rs"]
mod equivalence_tests;
#[cfg(test)]
#[path = "quiesces_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "tracked_tests.rs"]
mod tracked_tests;
