//! The guest agent's record of what is touched in the workspace, started
//! before any tenant process and drained as user 0.

use std::path::Path;
use std::sync::Arc;

use af_guest_wire::GUEST_USER;
use af_guest_wire::tree::{Tracked, Tracker, Untracked};
use rustix::fs::{Gid, Uid};

use crate::confine::FilesAs;
use crate::track::Watch;

/// The guest could not record what is touched in the workspace, so every
/// save reads every entry.
const EVENT_UNTRACKED: &str = "agent_track_unavailable";

/// The record of what is touched on the file system mounted at `disk`,
/// reporting what lies in `workspace` and the files the processes listed in
/// `leaf_procs` hold. When the kernel refuses one, that is logged and the
/// tracker says at every save that nothing is tracked, so each reads every
/// entry.
pub(super) fn tracker(disk: &Path, workspace: &Path, leaf_procs: &Path) -> Arc<dyn Tracker> {
    match Watch::over(disk, workspace, Some(leaf_procs)) {
        Ok(watch) => Arc::new(AsRoot(watch)),
        Err(failure) => {
            let (error_code, reason) = (failure.code().as_str(), failure.told());
            let event = EVENT_UNTRACKED;
            tracing::warn!(error_code, reason, event);
            Arc::new(Untracked)
        }
    }
}

/// The watch, drained as user 0: the guest agent acts on files as the guest
/// user, and opening what an event names by its handle is user 0's alone.
#[derive(Debug)]
struct AsRoot(Watch);

impl Tracker for AsRoot {
    fn touched(&self) -> Tracked {
        let (uid, gid) = GUEST_USER;
        let user = (Uid::from_raw(uid), Gid::from_raw(gid));
        FilesAs::root(user, || self.0.touched())
    }
}
