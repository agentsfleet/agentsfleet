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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
    )]

    use std::fs;
    use std::path::Path;
    use std::sync::PoisonError;

    use af_core::test_util::trace::Capture;
    use af_guest_wire::GUEST_USER;
    use af_guest_wire::tree::{Tracked, Whole};

    use super::{EVENT_UNTRACKED, tracker};
    use crate::track::tests::ONE_AT_A_TIME;

    /// A disk the kernel will not watch leaves a tracker that says, at every
    /// save, that nothing is tracked, and the refusal is logged once with its
    /// code and reason.
    #[test]
    fn a_disk_the_kernel_will_not_watch_leaves_every_save_reading_every_entry() {
        let capture = Capture::install();
        let scratch = tempfile::tempdir().unwrap();
        let absent = scratch.path().join("no-such-disk");

        let tracker = tracker(&absent, &absent, &absent);

        assert!(matches!(tracker.touched(), Tracked::Lost(Whole::Untracked)));
        assert!(matches!(tracker.touched(), Tracked::Lost(Whole::Untracked)));
        let logged = capture.only(EVENT_UNTRACKED);
        assert_eq!(logged.field("error_code"), Some("UZ-INTERNAL-003"));
        assert!(
            logged
                .field("reason")
                .is_some_and(|reason| reason.contains("input/output"))
        );
    }

    /// A drain by a thread that acts on files as the guest user still reports
    /// what was touched, since the tracker takes user 0's file identity for
    /// it; without privilege the watch is refused and every save reads every
    /// entry.
    #[test]
    fn a_drain_by_the_thread_acting_as_the_guest_user_reports_what_was_touched() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let scratch = tempfile::tempdir().unwrap();
        let workspace = scratch.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        let leaf = scratch.path().join("cgroup.procs");
        fs::write(&leaf, "").unwrap();
        let tracker = tracker(scratch.path(), &workspace, &leaf);
        fs::write(workspace.join("made"), b"tenant").unwrap();

        let drained = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    // SAFETY: changes only this thread's file-system user; no memory.
                    unsafe { libc::setfsuid(GUEST_USER.0) };
                    tracker.touched()
                })
                .join()
                .unwrap()
        });

        match drained {
            Tracked::Touched(touched) => {
                assert!(rustix::process::geteuid().is_root());
                assert!(
                    touched
                        .iter()
                        .any(|one| one.path.as_deref() == Some(Path::new("made"))),
                    "{touched:?}"
                );
            }
            Tracked::Lost(whole) => {
                assert!(!rustix::process::geteuid().is_root());
                assert_eq!(whole, Whole::Untracked);
            }
        }
    }
}
