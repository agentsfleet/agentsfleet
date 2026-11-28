//! The guest agent's record of what is touched in the workspace, started
//! before any tenant process, drained as user 0, and let go and started
//! again around a restore that unmounts the workspace's disk.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use af_guest_wire::GUEST_USER;
use af_guest_wire::tree::{Tracked, Tracker, Whole};
use afg_confine::files_as_root;

use crate::track::Watch;

/// The guest could not record what is touched in the workspace, so every
/// save reads every entry.
const EVENT_UNTRACKED: &str = "agent_track_unavailable";

/// The record of what is touched on one file system, while it is mounted.
///
/// The watch holds a file on the disk it marks, so a disk that is unmounted
/// is released first; with no watch, the tracker says at every save that
/// nothing is tracked, so each reads every entry.
#[derive(Debug)]
pub(super) struct Tracking {
    watch: Mutex<Option<Watch>>,
    disk: PathBuf,
    workspace: PathBuf,
    leaf_procs: PathBuf,
}

impl Tracking {
    /// Starts recording what is touched on the file system mounted at
    /// `disk`, reporting what lies in `workspace` and the files the
    /// processes listed in `leaf_procs` hold.
    pub(super) fn start(disk: &Path, workspace: &Path, leaf_procs: &Path) -> Arc<Self> {
        let tracking = Self {
            watch: Mutex::new(None),
            disk: disk.to_owned(),
            workspace: workspace.to_owned(),
            leaf_procs: leaf_procs.to_owned(),
        };
        tracking.rearm();
        Arc::new(tracking)
    }

    /// Lets the watch go, and with it every file it holds on the disk.
    pub(super) fn release(&self) {
        *self.watch() = None;
    }

    /// Starts the watch over what is mounted now. When the kernel refuses
    /// one, that is logged and nothing is tracked.
    pub(super) fn rearm(&self) {
        let started = Watch::over(&self.disk, &self.workspace, Some(&self.leaf_procs));
        *self.watch() = started
            .inspect_err(|failure| {
                let (error_code, reason) = (failure.code().as_str(), failure.told());
                let event = EVENT_UNTRACKED;
                tracing::warn!(error_code, reason, event);
            })
            .ok();
    }

    fn watch(&self) -> MutexGuard<'_, Option<Watch>> {
        // Nothing panics while the lock is held, so a poisoned one still
        // holds a whole value.
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Tracker for Tracking {
    /// Drained as user 0: the guest agent acts on files as the guest user,
    /// and opening what an event names by its handle is user 0's alone.
    fn touched(&self) -> Tracked {
        let untracked = Tracked::Lost(Whole::Untracked);
        let watch = self.watch();
        watch.as_ref().map_or(untracked, |watch| {
            files_as_root(GUEST_USER, || watch.touched())
        })
    }
}
