//! Everything one boot holds while its monitor runs, and the one release
//! every boot ends with.
//!
//! Each piece is kept as it is made, so a boot that fails releases exactly
//! what it made, and a parked or destroyed sandbox releases the same pieces
//! the same way: the monitor first, then the block device its workspace
//! drive was, its cgroup, its egress scope, its namespace and its chroot.

use std::sync::{Mutex, PoisonError};

use af_core::error_code::{Coded as _, Logged};
use afr_cgroup::RunCgroup;
use afr_firewall::{GuestNamespace, HostScope};
use afr_volume::Served;
use tokio::process::Child;

use super::Kept;
use crate::admission::Reservation;
use crate::jail::JailId;
use crate::lock::ImageLock;

/// The event a piece a release could not remove is logged under.
const EVENT_RELEASE_FAILED: &str = "sandbox_teardown_failed";

/// Everything one boot holds while its monitor runs; released once.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    pub(super) reservation: Option<Reservation>,
    pub(super) jail: Option<JailId>,
    pub(super) lock: Option<ImageLock>,
    /// The drive the workspace's volume is served as for this boot.
    pub(super) device: Option<Box<dyn Served>>,
    pub(super) namespace: Option<GuestNamespace>,
    pub(super) scope: Option<HostScope>,
    pub(super) cgroup: Option<RunCgroup>,
    /// The jailer's process, then the monitor's; behind a lock so whether it
    /// still runs is read through `&self`.
    pub(super) child: Mutex<Option<Child>>,
}

impl Parts {
    /// Whether the monitor still runs. The first look that finds it ended
    /// reaps it and tells `ended` how it ended; later looks say only that it
    /// does not run.
    pub(super) fn running(&self, ended: impl FnOnce(&str)) -> bool {
        let mut held = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(child) = held.as_mut() else {
            return false;
        };
        let how = match child.try_wait() {
            Ok(None) => return true,
            Ok(Some(status)) => status.to_string(),
            Err(unread) => unread.to_string(),
        };
        *held = None;
        drop(held);
        ended(&how);
        false
    }

    /// The monitor's process identifier, while it is held.
    pub(super) fn monitor_pid(&self) -> Option<u32> {
        self.child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(Child::id)
    }

    /// The monitor's process, when it was started and not yet reaped.
    /// Nothing panics while the lock is held, so a poisoned one still holds
    /// it whole.
    fn child(&mut self) -> &mut Option<Child> {
        self.child.get_mut().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stops the monitor and releases every piece of the boot in the order
    /// they were made, last first; the image and the sandbox's directory stay.
    /// What could not be released is logged and left for the boot sweep.
    pub(super) async fn release(&mut self, kept: &Kept) {
        if let Some(mut child) = self.child().take() {
            let _gone = child.start_kill();
            let _reaped = child.wait().await;
        }
        // After the monitor, which held it open: the device goes with the
        // boot, and the volume it served stays for the next one.
        let device = self.device.take();
        let removed = tokio::task::spawn_blocking(move || device.map(Served::remove)).await;
        if let Ok(Some(Err(error))) = removed {
            logged(kept, &error.into());
        }
        let cgroup = self.cgroup.take();
        let removed = tokio::task::spawn_blocking(move || cgroup.map(RunCgroup::remove)).await;
        if let Ok(Some(Err(error))) = removed {
            logged(kept, &error.into());
        }
        if let Some(scope) = self.scope.take()
            && let Err(error) = scope.remove()
        {
            logged(kept, &error.into());
        }
        if let Some(namespace) = self.namespace.take()
            && let Err(error) = namespace.remove()
        {
            logged(kept, &error.into());
        }
        if let Err(error) = kept.layout.clear_jail() {
            logged(kept, &error.into());
        }
        self.lock = None;
        self.jail = None;
        self.reservation = None;
    }
}

/// Logs a piece of `kept`'s boot that a release could not remove.
fn logged(kept: &Kept, error: &afr_engine::Error) {
    let sandbox_id = kept.id.as_str();
    let Logged { error_code, reason } = error.logged();
    let event = EVENT_RELEASE_FAILED;
    tracing::warn!(sandbox_id, error_code, reason, event);
}
