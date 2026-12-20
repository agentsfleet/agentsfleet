//! What one boot holds while its monitor runs, and the one release every boot
//! ends with, last piece first.

use std::io;
use std::os::fd::OwnedFd;
use std::sync::{Mutex, PoisonError};

use af_core::error_code::{Coded as _, Logged};
use afr_cgroup::RunCgroup;
use afr_firewall::{GuestNamespace, HostScope};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags};
use tokio::process::Child;

use super::Kept;
use crate::admission::Reservation;
use crate::jail::JailId;
use crate::lock::ImageLock;

/// The event a piece a release could not remove is logged under.
const EVENT_RELEASE_FAILED: &str = "sandbox_teardown_failed";

/// Everything one boot holds while its monitor runs; released once.
///
/// Field declaration order matches drop order: child/cgroup terminate before
/// egress scope/namespace unbind, before image lock and jail UID release.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    pub(super) child: Mutex<Option<Child>>,
    pub(super) cgroup: Option<RunCgroup>,
    pub(super) scope: Option<HostScope>,
    pub(super) namespace: Option<GuestNamespace>,
    pub(super) lock: Option<ImageLock>,
    pub(super) jail: Option<JailId>,
    pub(super) reservation: Option<Reservation>,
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
    #[cfg(test)]
    pub(super) fn monitor_pid(&self) -> Option<u32> {
        self.child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(Child::id)
    }

    /// Opens a `pidfd` for the live monitor while holding the child mutex so a
    /// concurrent `try_wait()` cannot reap and recycle the PID before `pidfd_open`.
    pub(super) fn open_monitor_pidfd(&self) -> io::Result<Option<OwnedFd>> {
        let mut held = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(child) = held.as_mut() else {
            return Ok(None);
        };
        if child.try_wait()?.is_some() {
            *held = None;
            return Ok(None);
        }
        let Some(pid) = child
            .id()
            .and_then(|raw| i32::try_from(raw).ok())
            .and_then(Pid::from_raw)
        else {
            return Ok(None);
        };
        match rustix::process::pidfd_open(pid, PidfdFlags::NONBLOCK) {
            Ok(fd) => Ok(Some(fd)),
            Err(Errno::SRCH) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Best-effort cgroup v2 atomic kill of all processes in this monitor's cgroup.
    pub(super) fn kill_cgroup(&self) {
        if let Some(cgroup) = self.cgroup.as_ref() {
            let _killed = cgroup.kill();
        }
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
        self.kill_cgroup();
        if let Some(mut child) = self.child().take() {
            let _gone = child.start_kill();
            let _reaped = child.wait().await;
        }
        let cgroup = self.cgroup.take();
        let scope = self.scope.take();
        let namespace = self.namespace.take();
        let layout = kept.layout.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            let cgroup_res = cgroup.map(RunCgroup::remove);
            let scope_res = scope.map(HostScope::remove);
            let ns_res = namespace.map(GuestNamespace::remove);
            let jail_res = layout.clear_jail();
            (cgroup_res, scope_res, ns_res, jail_res)
        })
        .await;
        if let Ok((cgroup_res, scope_res, ns_res, jail_res)) = outcome {
            if let Some(removal) = cgroup_res {
                released(kept, removal);
            }
            if let Some(removal) = scope_res {
                released(kept, removal);
            }
            if let Some(removal) = ns_res {
                released(kept, removal);
            }
            released(kept, jail_res);
        }
        self.lock = None;
        self.jail = None;
        self.reservation = None;
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        let Some(mut monitor) = self
            .child
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        if let Some(cgroup) = self.cgroup.as_ref() {
            let _killed = cgroup.kill();
        }
        let _gone = monitor.start_kill();
        // Only allow the JailId UID/GID back into the pool if we synchronously
        // proved the monitor has exited; otherwise abandon it for this process.
        if !matches!(monitor.try_wait(), Ok(Some(_)))
            && let Some(jail) = self.jail.take()
        {
            jail.abandon();
        }
    }
}

/// Logs a piece of `kept`'s boot that a release could not remove, when
/// `removal` says so.
fn released<E: Into<afr_engine::Error>>(kept: &Kept, removal: Result<(), E>) {
    if let Err(error) = removal {
        let sandbox_id = kept.id.as_str();
        let error: afr_engine::Error = error.into();
        let Logged { error_code, reason } = error.logged();
        let event = EVENT_RELEASE_FAILED;
        tracing::warn!(sandbox_id, error_code, reason, event);
    }
}

#[cfg(test)]
#[path = "parts_tests.rs"]
mod tests;
