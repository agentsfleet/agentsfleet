//! A running microVM, and one stopped between two runs of its fleet with
//! only its disk kept.

use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use af_core::id::Uuid7;
use afr_engine::error::egress_refused;
use afr_engine::{
    Allowlist, EgressEnforcer, EgressPlan, EgressRefusal, Environment, Generation, Granted, Killed,
    Limits, Network, ParkMode, Parked, Quiescence, Result, Sandbox, SandboxState, Snapshots,
    enforce,
};
use afr_guest_client::{Client, GuestAgent};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use super::build::boot;
use super::parts::Parts;
use super::{Kept, Plan, Reach, Shared, lost};
use crate::capabilities::CAPABILITIES;
use crate::config::FirecrackerTuning;

/// One running microVM and the connection to its guest agent.
#[derive(Debug)]
pub(crate) struct Vm {
    shared: Arc<Shared>,
    kept: Kept,
    client: Client,
    parts: Parts,
    /// Whether [`Sandbox::kill`] ended its monitor, so its end is not a loss.
    killed: AtomicBool,
}

impl Vm {
    /// The microVM `kept` describes, booted with `parts`, its guest agent on
    /// `client`.
    pub(crate) const fn new(shared: Arc<Shared>, kept: Kept, client: Client, parts: Parts) -> Self {
        Self {
            shared,
            kept,
            client,
            parts,
            killed: AtomicBool::new(false),
        }
    }

    /// Whether its monitor still runs. One the host ended while the engine
    /// held it running, which no kill of the engine's ended, is logged lost
    /// the first time it is found ended: its run's calls fail, and only it.
    fn monitor(&self) -> SandboxState {
        let killed = self.killed.load(Ordering::Acquire);
        let running = self.parts.running(|how| {
            if !killed {
                lost(how);
            }
        });
        if running {
            SandboxState::Running
        } else {
            SandboxState::Ended
        }
    }

    /// Stops the monitor and releases every piece of its boot; the disk and
    /// the directory stay. Hands back what a resume boots from.
    pub(crate) async fn release(self: Box<Self>) -> Kept {
        let _found = self.monitor();
        let Self {
            kept,
            client,
            mut parts,
            ..
        } = *self;
        parts.release(&kept).await;
        // Closed only now: the guest agent thaws a leaf its connection leaves
        // frozen, and a park's leaf stays frozen until nothing of the guest
        // runs.
        drop(client);
        kept
    }

    /// Stops every tenant process and flushes the guest's writes to its
    /// drives through its guest agent, within the time those writes can take.
    async fn sync(&self) -> Result<()> {
        let tuning = &self.shared.config.tuning;
        synced(
            &self.client,
            sync_deadline(self.kept.granted.limits(), tuning),
        )
        .await
    }
}

/// How long a guest's sync may run. Every write it flushes is a dirty page
/// held in the guest's memory, which its frozen tenant processes add none
/// to, and the workspace drive's rate limiter lets through at most
/// `io_bytes_per_second`, so the flush takes at most its memory over that
/// rate; the guest agent's round trip is held to the ready timeout, as a
/// boot's is.
pub(super) fn sync_deadline(granted: &Limits, tuning: &FirecrackerTuning) -> Duration {
    let flush = granted
        .memory_bytes
        .div_ceil(tuning.io_bytes_per_second.max(1));
    Duration::from_secs(flush).saturating_add(tuning.ready_timeout)
}

/// Freezes the tenant leaf through `client`, then flushes the guest page cache
/// within `within` so writes survive the monitor's end.
pub(super) async fn synced(client: &Client, within: Duration) -> Result<()> {
    client.freeze_tenant().await?;
    Ok(client.sync(within).await?)
}

#[async_trait::async_trait]
impl Sandbox for Vm {
    fn id(&self) -> &Uuid7 {
        &self.kept.id
    }

    fn environment(&self) -> &Environment {
        &self.kept.environment
    }

    fn granted(&self) -> &Granted {
        &self.kept.granted
    }

    fn agent(&self) -> &dyn GuestAgent {
        &self.client
    }

    fn is_virgin(&self) -> bool {
        self.client.is_virgin()
    }

    fn state(&self) -> SandboxState {
        self.monitor()
    }

    /// The guest agent's own proof that nothing it accepted still runs; of a
    /// guest whose monitor has ended, that nothing runs at all, with no
    /// guest agent left to ask.
    async fn quiesce(&self) -> Result<Quiescence> {
        if self.monitor() == SandboxState::Ended {
            return Ok(Quiescence::Quiet);
        }
        Ok(if self.client.recovery_idle().await? {
            Quiescence::Quiet
        } else {
            Quiescence::Busy
        })
    }

    /// Stops its tenant processes, flushes the guest's writes and ends the
    /// monitor with them still stopped, keeping the disk. A park it cannot
    /// confirm ends the monitor all the same, and the disk goes.
    async fn park(self: Box<Self>, mode: ParkMode) -> Result<Box<dyn Parked>> {
        let synced = match CAPABILITIES.require_park(mode) {
            Ok(()) => self.sync().await,
            Err(refused) => Err(refused),
        };
        let shared = Arc::clone(&self.shared);
        let kept = self.release().await;
        match synced {
            Ok(()) => Ok(Box::new(Stopped { shared, kept })),
            Err(error) => {
                remove(&kept);
                Err(error)
            }
        }
    }

    async fn egress(&mut self, plan: EgressPlan<'_>) -> Result<()> {
        let within = self.shared.config.tuning.ready_timeout;
        enforce(self, plan, within).await
    }

    /// Its snapshots: a save quiesces through them, and a take, restore or
    /// forget reaches the chunk store its build was handed.
    fn snapshots(&self) -> Option<&dyn Snapshots> {
        Some(self)
    }

    /// Ends the monitor and waits until it has: nothing of the guest runs
    /// after it, so nothing writes to its disk.
    async fn kill(&self) -> Killed {
        self.killed.store(true, Ordering::Release);
        let held = match self.parts.open_monitor_pidfd() {
            Ok(Some(fd)) => fd,
            Ok(None) => {
                self.parts.kill_cgroup();
                return Killed::Settled;
            }
            Err(unproved) => return Killed::Unsettled(unproved.into()),
        };
        self.parts.kill_cgroup();
        match ended(held).await {
            Ok(()) => {
                // Reaped here, so the next look finds no monitor to ask.
                let _ended = self.monitor();
                Killed::Settled
            }
            Err(unproved) => Killed::Unsettled(unproved.into()),
        }
    }

    async fn destroy(self: Box<Self>) -> Result<()> {
        let kept = self.release().await;
        let dir = kept.layout.dir().to_owned();
        tokio::task::spawn_blocking(move || fs::remove_dir_all(dir))
            .await
            .map_err(io::Error::other)??;
        Ok(())
    }
}

/// Opens a non-blocking process descriptor for `pid`, or returns `None` when
/// the process has already exited.
pub(super) fn open_pidfd(pid: Pid) -> io::Result<Option<OwnedFd>> {
    unless_gone(rustix::process::pidfd_open(pid, PidfdFlags::NONBLOCK))
}

/// Kills the process `held` refers to and returns once it has ended. Because
/// `held` was opened while holding the child mutex, the signal and wait target
/// that exact process with zero PID-reuse race.
async fn ended(held: OwnedFd) -> io::Result<()> {
    unless_gone(rustix::process::pidfd_send_signal(&held, Signal::KILL))?;
    // A process descriptor reads ready once its process has ended.
    // SAFETY: `held` owns its open descriptor, which moves into the
    // registration and stays open and the same until that is dropped.
    let ending = unsafe { AsyncFd::register_with_interest(held, Interest::READABLE) }?;
    ending.readable().await?.retain_ready();
    Ok(())
}

/// What `result` holds, or none when the process it was asked of has ended
/// already, which is what an ending wants; any other refusal is the error.
fn unless_gone<T>(result: rustix::io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(held) => Ok(Some(held)),
        Err(Errno::SRCH) => Ok(None),
        Err(refused) => Err(refused.into()),
    }
}

#[async_trait::async_trait]
impl EgressEnforcer for Vm {
    /// A new allowlist refills the tap's set in one transaction, then
    /// replaces the guest's hosts file with its names; a plan reaching what
    /// the guest was booted to reach, with no set, changes nothing. A plan for
    /// another kind of network is refused: the tap was chosen at boot.
    async fn apply(&mut self, plan: EgressPlan<'_>) -> Result<()> {
        match (
            &self.kept.plan.reach,
            plan.network,
            self.parts.scope.as_mut(),
        ) {
            (Reach::Allowed(_), Network::Allowed(allowlist), Some(scope)) => {
                scope.refill(allowlist)?;
                resolve(&self.client, allowlist).await?;
            }
            (Reach::Public, Network::Host, _) | (Reach::Isolated, Network::Isolated, _) => {}
            _other => return Err(egress_refused(EgressRefusal::NoScope)),
        }
        self.kept.plan = Plan::from(plan);
        Ok(())
    }

    /// The plan given last when the host table reads back what it needs:
    /// the allowlist's addresses in its set, or a public table's empty one;
    /// with no tap, the plan, which nothing changes.
    async fn in_force(&self) -> Result<Option<Generation>> {
        let plan = &self.kept.plan;
        let Some(scope) = self.parts.scope.as_ref() else {
            return Ok(Some(plan.generation));
        };
        let held = scope.enforced()?;
        let wanted = plan.addresses().unwrap_or_default();
        Ok((held == wanted).then_some(plan.generation))
    }
}

/// A microVM whose monitor stopped, its disk kept.
#[derive(Debug)]
struct Stopped {
    shared: Arc<Shared>,
    kept: Kept,
}

#[async_trait::async_trait]
impl Parked for Stopped {
    fn id(&self) -> &Uuid7 {
        &self.kept.id
    }

    fn mode(&self) -> ParkMode {
        ParkMode::Stop
    }

    /// Boots a fresh guest on the kept disk under the last egress plan.
    async fn resume(self: Box<Self>) -> Result<Box<dyn Sandbox>> {
        let Self { shared, kept } = *self;
        let dir = kept.layout.dir().to_owned();
        let booted = match shared.admission.admit() {
            Ok(reservation) => boot(&shared, kept, reservation).await,
            Err(refused) => Err(refused),
        };
        match booted {
            Ok(vm) => {
                // Resumed disks are never virgin, so snapshot restore must renew.
                vm.client.mark_used();
                Ok(Box::new(vm))
            }
            Err(error) => {
                let _left_for_the_sweep = fs::remove_dir_all(dir);
                Err(error)
            }
        }
    }

    async fn destroy(self: Box<Self>) -> Result<()> {
        let dir = self.kept.layout.dir().to_owned();
        tokio::task::spawn_blocking(move || fs::remove_dir_all(dir))
            .await
            .map_err(io::Error::other)??;
        Ok(())
    }
}

/// Replaces the guest hosts file so every lookup resolves `allowlist` only.
async fn resolve(client: &Client, allowlist: &Allowlist) -> Result<()> {
    Ok(client.hosts(&allowlist.hosts_file()).await?)
}

/// Removes a sandbox's directory, leaving what will not go for the boot sweep.
fn remove(kept: &Kept) {
    let _left_for_the_sweep = fs::remove_dir_all(kept.layout.dir());
}

#[path = "snapshot.rs"]
mod snapshot;

#[cfg(test)]
#[path = "vm_tests.rs"]
mod tests;
