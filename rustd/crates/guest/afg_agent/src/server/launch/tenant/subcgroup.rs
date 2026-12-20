//! Per-process cgroup v2 sub-cgroup lifecycle under `/sys/fs/cgroup/tenant`.
//!
//! When the guest runs with `/sys/fs/cgroup/tenant/cgroup.subtree_control`
//! carrying `+memory +pids`, every spawned process is placed inside its own
//! `proc-<id>` sub-cgroup created and removed through [`RootOps`] so the tenant
//! directory stays owned by root while the guest agent acts on workspace files
//! as the sandbox user.

use std::fmt;
use std::fs::File;
use std::io::{self, Write as _};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use af_cgroup::{Freezer, PROC_PREFIX, SubCgroup, is_populated};
use af_guest_wire::error::{self, Result};
use rustix::io::FdFlags;

use super::{OOM_KILL, PIDS_REFUSED, SELF, Tenant, count};

/// Executes root-owned cgroup directory mutations when the guest agent runs
/// with `fsuid=GUEST_USER`.
pub trait RootOps: Send + Sync + fmt::Debug {
    /// Creates `parent/<name>` and opens its control descriptors as user 0.
    ///
    /// # Errors
    /// Propagates any `af_cgroup` creation or open failure.
    fn create_subcgroup(&self, parent: &Path, name: &str) -> af_cgroup::Result<SubCgroup>;

    /// Drops held descriptors and removes the empty sub-cgroup directory as user 0.
    ///
    /// # Errors
    /// Propagates any `af_cgroup` directory removal failure.
    fn remove_subcgroup(&self, sub: SubCgroup) -> af_cgroup::Result<()>;
}

/// Runs sub-cgroup operations directly under the calling thread's current credentials.
#[derive(Debug, Default, Clone, Copy)]
pub struct DirectRootOps;

impl RootOps for DirectRootOps {
    fn create_subcgroup(&self, parent: &Path, name: &str) -> af_cgroup::Result<SubCgroup> {
        SubCgroup::create(parent, name)
    }

    fn remove_subcgroup(&self, sub: SubCgroup) -> af_cgroup::Result<()> {
        sub.remove()
    }
}

/// Per-process cgroup placement handle created before `fork` and torn down on exit or kill.
pub(crate) trait ProcessPlacement: Send + Sync + fmt::Debug {
    /// Clones a `cgroup.procs` descriptor before `fork` so `pre_exec` performs a
    /// single async-signal-safe `write(b"0")` with no locks or allocations.
    ///
    /// # Errors
    /// Propagates descriptor duplication errors.
    fn enter_fd(&self) -> io::Result<Option<File>>;

    /// Fallback entry hook used only when no `cgroup.procs` descriptor is cloned
    /// (for non-cgroup placements and refusal tests).
    ///
    /// # Errors
    /// Propagates the underlying placement refusal.
    fn enter_fallback(&self) -> io::Result<()> {
        Ok(())
    }

    /// Writes `1` to `cgroup.kill`, waits for `populated 0`, and removes `proc-<id>`.
    ///
    /// # Errors
    /// Propagates cgroup kill, drain, or `rmdir` failures.
    fn kill_and_remove(&self) -> io::Result<()> {
        Ok(())
    }

    /// Whether processes remain alive inside this process's sub-cgroup.
    ///
    /// # Errors
    /// Propagates `cgroup.events` read failures.
    fn is_populated(&self) -> io::Result<bool> {
        Ok(false)
    }

    /// Sub-cgroup directory name (`proc-<id>`) when isolated.
    fn cgroup_name(&self) -> Option<&str> {
        None
    }
}

/// Shared sub-cgroup directory and recursive `cgroup.events` descriptor owned by [`super::Tenant`].
#[derive(Debug)]
pub(super) struct SubCgroupPool {
    dir: PathBuf,
    cgroup_events: File,
    root_ops: Arc<dyn RootOps>,
    next_seq: AtomicU64,
}

impl SubCgroupPool {
    pub(super) fn new(dir: PathBuf, cgroup_events: File, root_ops: Arc<dyn RootOps>) -> Self {
        Self {
            dir,
            cgroup_events,
            root_ops,
            next_seq: AtomicU64::new(0),
        }
    }

    /// Whether the tenant cgroup and all `proc-*` descendants contain zero live processes.
    pub(super) fn is_empty(&self) -> io::Result<bool> {
        Ok(!is_populated(&self.cgroup_events)?.unwrap_or(false))
    }

    /// Allocates `/sys/fs/cgroup/tenant/proc-<seq>` with a process-lifetime
    /// monotonic sequence number so reconnects never collide on stale names.
    pub(super) fn allocate(
        self: &Arc<Self>,
        _process_id: u64,
        _daemon: bool,
    ) -> Result<Arc<dyn ProcessPlacement>> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let name = format!("{PROC_PREFIX}{seq}");
        let sub = self
            .root_ops
            .create_subcgroup(&self.dir, &name)
            .map_err(|err| error::tenant_unavailable(io::Error::other(err)))?;
        Ok(Arc::new(SubCgroupGuard {
            name,
            sub: Mutex::new(Some(sub)),
            pool: Arc::clone(self),
        }))
    }
}

/// Owns one `proc-<seq>` sub-cgroup from spawn through `cgroup.kill` and `rmdir`.
#[derive(Debug)]
struct SubCgroupGuard {
    name: String,
    sub: Mutex<Option<SubCgroup>>,
    pool: Arc<SubCgroupPool>,
}

impl SubCgroupGuard {
    fn lock_sub(&self) -> MutexGuard<'_, Option<SubCgroup>> {
        self.sub.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ProcessPlacement for SubCgroupGuard {
    fn enter_fd(&self) -> io::Result<Option<File>> {
        let guard = self.lock_sub();
        let sub = guard
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(Some(sub.procs().try_clone()?))
    }

    fn kill_and_remove(&self) -> io::Result<()> {
        let Some(sub) = self.lock_sub().take() else {
            return Ok(());
        };
        let kill_res = sub.kill_and_wait();
        let rm_res = self.pool.root_ops.remove_subcgroup(sub);
        kill_res.map_err(io::Error::other)?;
        rm_res.map_err(io::Error::other)
    }

    fn is_populated(&self) -> io::Result<bool> {
        let guard = self.lock_sub();
        let Some(sub) = guard.as_ref() else {
            return Ok(false);
        };
        sub.is_populated().map_err(io::Error::other)
    }

    fn cgroup_name(&self) -> Option<&str> {
        Some(&self.name)
    }
}

impl Drop for SubCgroupGuard {
    fn drop(&mut self) {
        let Some(sub) = self.lock_sub().take() else {
            return;
        };
        let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
        let cgroup = self.name.as_str();
        if let Err(reason) = sub.kill_and_wait() {
            let event = "agent_subcgroup_drop_kill_failed";
            tracing::warn!(event, error_code, cgroup, %reason);
        }
        if let Err(reason) = self.pool.root_ops.remove_subcgroup(sub) {
            let event = "agent_subcgroup_drop_remove_failed";
            tracing::warn!(event, error_code, cgroup, %reason);
        }
    }
}

/// Adapter used when a [`super::Placement`] places processes directly without per-process sub-cgroups.
#[derive(Debug)]
pub(super) struct DirectPlacement(pub(super) Arc<dyn super::Placement>);

impl ProcessPlacement for DirectPlacement {
    fn enter_fd(&self) -> io::Result<Option<File>> {
        Ok(None)
    }

    fn enter_fallback(&self) -> io::Result<()> {
        self.0.enter()
    }
}

/// Resolves per-process placement for `process_id`: a dedicated `proc-<id>`
/// sub-cgroup when `placement` uses sub-cgroups, or a flat adapter over `placement`.
pub(crate) fn prepare_process(
    placement: &Arc<dyn super::Placement>,
    process_id: u64,
    daemon: bool,
) -> Result<Arc<dyn ProcessPlacement>> {
    Ok(placement
        .prepare_process(process_id, daemon)?
        .unwrap_or_else(|| Arc::new(DirectPlacement(Arc::clone(placement)))))
}

/// Attaches the async-signal-safe `pre_exec` cgroup move hook for `placement`.
pub(crate) fn attach_pre_exec(
    command: &mut std::process::Command,
    placement: &Arc<dyn ProcessPlacement>,
) -> Result<()> {
    use std::os::unix::process::CommandExt as _;

    if let Some(procs) = placement.enter_fd().map_err(error::tenant_unavailable)? {
        // SAFETY: `procs` is a live close-on-exec descriptor cloned before `fork`.
        // One unbuffered `write` of `b"0"` makes a single async-signal-safe syscall
        // with zero locks and zero allocations.
        unsafe {
            command.pre_exec(move || (&procs).write(SELF).map(drop));
        }
    } else {
        let fallback = Arc::clone(placement);
        // SAFETY: `fallback.enter_fallback()` delegates to `Placement::enter()`, which
        // makes at most one async-signal-safe `write` syscall and allocates nothing.
        unsafe {
            command.pre_exec(move || fallback.enter_fallback());
        }
    }
    Ok(())
}

impl Tenant {
    /// Configures a tenant leaf whose `cgroup.subtree_control` delegates
    /// `+memory +pids` to per-process `proc-<id>` sub-cgroups under `dir`.
    ///
    /// # Errors
    /// A descriptor refuses close-on-exec, or `cgroup.events`, `memory.events`,
    /// or `pids.events` fails validation.
    pub fn with_subcgroups(
        dir: PathBuf,
        cgroup_events: OwnedFd,
        events: OwnedFd,
        pids_events: OwnedFd,
        freezer: Freezer,
        root_ops: Arc<dyn RootOps>,
    ) -> Result<Self> {
        let (cgroup_events, events, pids_events) = (
            File::from(cgroup_events),
            File::from(events),
            File::from(pids_events),
        );
        let seen = [&cgroup_events, &events, &pids_events]
            .into_iter()
            .try_for_each(|held| rustix::io::fcntl_setfd(held, FdFlags::CLOEXEC))
            .map_err(io::Error::from)
            .and_then(|()| is_populated(&cgroup_events).map(drop))
            .and_then(|()| count(&pids_events, PIDS_REFUSED))
            .and_then(|_refused| count(&events, OOM_KILL))
            .map_err(error::tenant_unavailable)?;
        let pool = Arc::new(SubCgroupPool::new(dir, cgroup_events, root_ops));
        Ok(Self {
            procs: None,
            events,
            pids_events,
            subcgroups: Some(pool),
            seen: AtomicU64::new(seen),
            freezer,
            held: AtomicBool::new(false),
            freeze_lock: Mutex::new(()),
        })
    }
}
