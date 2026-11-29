//! What one boot holds while its monitor runs, and the one release every boot
//! ends with, last piece first.

use std::sync::{Mutex, PoisonError};

use af_core::error_code::{Coded as _, Logged};
use afr_cgroup::RunCgroup;
use afr_firewall::{GuestNamespace, HostScope};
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
    /// The jailer's process, then the monitor's; behind a lock so whether it
    /// still runs is read through `&self`. Declared first, so a boot dropped
    /// without its release kills its monitor before any other piece drops:
    /// no guest outlives its scope's socket or its namespace.
    pub(super) child: Mutex<Option<Child>>,
    pub(super) reservation: Option<Reservation>,
    pub(super) jail: Option<JailId>,
    pub(super) lock: Option<ImageLock>,
    pub(super) namespace: Option<GuestNamespace>,
    pub(super) scope: Option<HostScope>,
    pub(super) cgroup: Option<RunCgroup>,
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
