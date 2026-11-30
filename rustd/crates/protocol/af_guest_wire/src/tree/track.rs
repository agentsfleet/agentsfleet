//! What was touched between a save's walks, as the guest's tracker reports
//! it, kept until a walk that read it commits.
//!
//! ```text
//!   walk n drains the tracker     each thing touched is kept for quiesce n,
//!                                 or for quiesce n + 1 while a tenant holds it
//!   release(p, Some(generation))  everything kept for a quiesce up to p goes
//!   release(p, None)              all of it stays for the next walk
//! ```
//!
//! A tracker that lost events says so, and every walk reads the whole
//! workspace until one walked after the loss commits: a partial record is
//! never trusted.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// What records the changes between walks; the guest hands one in.
pub trait Tracker: Send + Sync + fmt::Debug {
    /// Everything touched since the last call, or why that is not known.
    fn touched(&self) -> Tracked;
}

/// One drain of a tracker.
#[derive(Debug)]
pub enum Tracked {
    /// Everything touched since the last drain.
    Touched(Vec<Touched>),
    /// Something may have been touched unseen.
    Lost(Whole),
}

/// One thing a tenant process or the guest agent touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    /// Where, inside the workspace; none when only its inode is known.
    pub path: Option<PathBuf>,
    /// Its inode, when a name of it other than `path` may have been touched
    /// too: it has several names, or the name it was touched through is no
    /// longer its name.
    pub inode: Option<u64>,
    /// Whether the name was made, removed or moved, so what it names may be
    /// another entry.
    pub bound: bool,
    /// Whether a tenant process still holds it open or mapped, so it may
    /// change again with no event: the next walk reads it too.
    pub held: bool,
}

/// Why a walk read every entry instead of only what was touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whole {
    /// Nothing tracks changes here.
    Untracked,
    /// No committed walk is the parent's: a first save, a lost record, or
    /// the save after a restore.
    NoRecord,
    /// The kernel dropped events because its queue was full.
    Overflowed,
    /// The tracker could not read or resolve what was touched.
    TrackerFailed,
    /// The tenant's environment was ended and built again.
    Renewed,
    /// A quiesce committed after a later one had.
    Unordered,
    /// The clock stands before the committed walk's tick.
    ClockBack,
    /// What was touched does not fit the committed walk, so something
    /// changed unseen.
    Inconsistent,
}

impl Whole {
    /// The reason as a log field names it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Untracked => "untracked",
            Self::NoRecord => "no_record",
            Self::Overflowed => "overflowed",
            Self::TrackerFailed => "tracker_failed",
            Self::Renewed => "renewed",
            Self::Unordered => "unordered",
            Self::ClockBack => "clock_back",
            Self::Inconsistent => "inconsistent",
        }
    }
}

/// The tracker of a workspace nothing tracks: every walk reads every entry.
#[derive(Debug, Clone, Copy)]
pub struct Untracked;

impl Tracker for Untracked {
    fn touched(&self) -> Tracked {
        Tracked::Lost(Whole::Untracked)
    }
}

/// A touched thing as it is kept: a path, or an inode whose names are looked
/// up in the committed walk.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Touch {
    Path(PathBuf),
    Inode(u64),
}

/// Until when a touched thing is kept, and whether its name was rebound.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mark {
    pub(crate) bound: bool,
    /// The first quiesce whose commit lets it go.
    until: u64,
}

/// Everything touched since the committed walk, and whether that is all.
#[derive(Debug, Default)]
pub(crate) struct Touches {
    pub(crate) kept: BTreeMap<Touch, Mark>,
    /// The first quiesce whose commit makes the record whole again, and why it
    /// is not.
    lost: Option<(u64, Whole)>,
    /// The newest quiesce committed.
    newest: Option<u64>,
}

impl Touches {
    /// Keeps what quiesce `quiesce`'s walk drained.
    pub(crate) fn take(&mut self, quiesce: u64, drained: Tracked) {
        let touched = match drained {
            Tracked::Touched(touched) => touched,
            Tracked::Lost(why) => return self.lose(quiesce, why),
        };
        for one in touched {
            let mark = Mark {
                bound: one.bound,
                until: quiesce.saturating_add(u64::from(one.held)),
            };
            if let Some(inode) = one.inode {
                self.keep(Touch::Inode(inode), mark);
            }
            match one.path {
                Some(path) if inside(&path) => self.keep(Touch::Path(path), mark),
                Some(_outside) => self.lose(quiesce, Whole::TrackerFailed),
                None => {}
            }
        }
    }

    fn keep(&mut self, touch: Touch, mark: Mark) {
        let kept = self.kept.entry(touch).or_default();
        kept.bound |= mark.bound;
        kept.until = kept.until.max(mark.until);
    }

    /// The record is not whole until a quiesce numbered `from` or later commits.
    pub(crate) fn lose(&mut self, from: u64, why: Whole) {
        if self.lost.is_none_or(|(until, _)| until <= from) {
            self.lost = Some((from, why));
        }
    }

    /// Why the record cannot be trusted, if it cannot.
    pub(crate) fn lost(&self) -> Option<Whole> {
        self.lost.map(|(_, why)| why)
    }

    /// Quiesce `quiesce` committed: what its walk read goes. `next` is the number
    /// the next walk takes, so a commit behind a newer one loses the record
    /// until a walk still to come commits.
    pub(crate) fn commit(&mut self, quiesce: u64, next: u64) {
        self.kept.retain(|_, mark| mark.until > quiesce);
        if self.lost.is_some_and(|(until, _)| until <= quiesce) {
            self.lost = None;
        }
        if self.newest.is_some_and(|newest| newest > quiesce) {
            self.lose(next, Whole::Unordered);
        }
        self.newest = self.newest.max(Some(quiesce));
    }
}

/// Whether `path` names something below the workspace by name alone.
fn inside(path: &Path) -> bool {
    let mut components = path.components().peekable();
    components.peek().is_some() && components.all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
#[path = "track_tests.rs"]
mod tests;
