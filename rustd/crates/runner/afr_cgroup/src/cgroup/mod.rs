//! One cgroup v2 per run: its limits, its leaf, and the kill that ends its
//! whole tree.
//!
//! The run's cgroup holds the limits and no process. The engine's own
//! processes, a microVM's jailer and the monitor it becomes, run in its
//! `sandbox` leaf. Every process a run's code starts is the guest kernel's:
//! the host sees none of them, and the guest makes a cgroup of its own for
//! them.
//!
//! Plain writes to the control files the kernel publishes. `cgroups-rs` does
//! v2 and `cgroup.kill`, but carries a D-Bus client for its systemd manager;
//! the few files a run needs do not justify that.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use af_cgroup::{CGROUP_PROCS, SUBTREE_CONTROL};
use afr_engine::{Limits, REQUIRED_CONTROLLERS};
use backon::{BlockingRetryable as _, ConstantBuilder};

use crate::error::{Result, cgroup, cgroup_left};

mod delegated;

pub use self::delegated::{
    MECHANISM_DELEGATED_CGROUP, SELF_CGROUP_PATH, delegated_controllers, delegated_root,
    enable_controllers,
};

/// Memory a cgroup may hold before the kernel reclaims or kills.
const MEMORY_MAX: &str = "memory.max";
/// Memory past which the kernel slows a cgroup's allocations and reclaims,
/// rather than kills.
const MEMORY_HIGH: &str = "memory.high";
/// Swap a cgroup may use; zero, so a runaway is killed rather than paged out.
const MEMORY_SWAP_MAX: &str = "memory.swap.max";
/// Processor bandwidth: a quota per period, both in microseconds.
const CPU_MAX: &str = "cpu.max";
/// Writing `1` kills every process in the cgroup and its descendants.
const CGROUP_KILL: &str = "cgroup.kill";
/// The leaf the engine's own processes run in.
pub const SANDBOX_LEAF: &str = "sandbox";
/// What `cgroup.kill` and a zeroed `memory.swap.max` are written.
const KILL: &str = "1";
/// No swap at all.
const NO_SWAP: &str = "0";
/// The event a cgroup left behind after a failed create is logged under.
const EVENT_CGROUP_LEFT: &str = "sandbox_cgroup_left";
/// The bandwidth period every quota is a share of.
const CPU_PERIOD_MICROS: u64 = 100_000;
/// Thousandths of a core in one core.
const MILLIS_PER_CORE: u64 = 1_000;
/// How often a killed cgroup's removal is retried while its last process dies.
const DRAIN_POLL: Duration = Duration::from_millis(5);
/// How many retries before removal gives up: five seconds' worth.
const DRAIN_TRIES: usize = 1_000;

/// Minimum CFS quota Linux accepts for `cpu.max` (1 ms in microseconds).
const MIN_CPU_QUOTA_MICROS: u64 = 1_000;

/// Workspace-disk throughput, each way, in bytes per second.
pub const DEFAULT_IO_BYTES_PER_SECOND: u64 = 200 * 1024 * 1024;

/// One run's cgroup. Removing it is the only cleanup, and dropping an
/// unremoved handle best-effort kills and removes its directories.
#[derive(Debug)]
pub struct RunCgroup {
    dir: PathBuf,
    removed: bool,
}

impl RunCgroup {
    /// Makes the cgroup `name` under the delegated `root`, writes `limits`,
    /// its memory capped `write_cache_bytes` above its throttle, and makes
    /// its leaf.
    ///
    /// `write_cache_bytes` is room for the host's cache of the run's unsaved
    /// disk writes, which the kernel writes back under the throttle rather
    /// than kill for; the engine that makes the cgroup chooses it.
    ///
    /// # Errors
    /// A directory cannot be made, or a control file refuses its value; what
    /// was made is removed again before the error returns.
    pub fn create(
        root: &Path,
        name: &str,
        limits: &Limits,
        write_cache_bytes: u64,
    ) -> Result<Self> {
        let mut components = Path::new(name).components();
        let valid_name =
            matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none();
        if !valid_name {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cgroup name must be a single path component",
            )
            .into());
        }
        let made = Self {
            dir: root.join(name),
            removed: false,
        };
        fs::create_dir(&made.dir)?;
        made.configured(limits, write_cache_bytes)
    }

    /// Writes the limits and makes the leaf of a cgroup whose directory is
    /// made; what was made is removed again when either is refused.
    fn configured(self, limits: &Limits, write_cache_bytes: u64) -> Result<Self> {
        match self
            .limit(limits, write_cache_bytes)
            .and_then(|()| self.make_leaf())
        {
            Ok(()) => Ok(self),
            Err(error) => Err(self.undo(error)),
        }
    }

    /// Adopts a cgroup a previous run of this host left behind, to remove it.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub const fn leftover(dir: PathBuf) -> Self {
        Self {
            dir,
            removed: false,
        }
    }

    /// Removes a cgroup whose limits were refused, then hands the refusal back.
    /// Nothing has joined it yet, so its directories are all there is.
    fn undo(mut self, refusal: crate::Error) -> crate::Error {
        self.removed = true;
        if let Err(leftover) = self.remove_dirs() {
            let error_code = refusal.code().as_str();
            let reason = leftover.to_string();
            let event = EVENT_CGROUP_LEFT;
            let message = format_args!("a cgroup whose limits failed could not be removed");
            tracing::warn!(message, error_code, reason, event);
        }
        refusal
    }

    /// Writes the run's limits: its memory throttled at `limits`' memory and
    /// capped `write_cache_bytes` above it. The host's cache of a guest's
    /// unsaved image writes is charged here, so past the throttle the kernel
    /// slows the writer and writes the pages back rather than killing the
    /// monitor. `limits`' process count is the tenant's, which the guest
    /// enforces on its own tenant leaf; the monitor's threads are the
    /// engine's, so no `pids.max` is written here.
    fn limit(&self, limits: &Limits, write_cache_bytes: u64) -> Result<()> {
        let quota = (u64::from(limits.cpu_millis) * CPU_PERIOD_MICROS)
            .div_euclid(MILLIS_PER_CORE)
            .max(MIN_CPU_QUOTA_MICROS);
        let cap = limits.memory_bytes.saturating_add(write_cache_bytes);
        self.write(MEMORY_MAX, &cap.to_string())?;
        self.write(MEMORY_HIGH, &limits.memory_bytes.to_string())?;
        self.write(CPU_MAX, &format!("{quota} {CPU_PERIOD_MICROS}"))?;
        // Present only where the kernel accounts swap; absent, there is no swap
        // for a runaway to hide in. Only `NotFound` is skipped so permission
        // errors surface rather than silently bypassing swap disablement.
        match OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(self.dir.join(MEMORY_SWAP_MAX))
        {
            Ok(mut swap) => swap
                .write_all(NO_SWAP.as_bytes())
                .map_err(cgroup(MEMORY_SWAP_MAX))?,
            Err(missing) if missing.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(cgroup(MEMORY_SWAP_MAX)(error)),
        }
        Ok(())
    }

    /// Hands the run's controllers to its leaf and makes it. The leaf carries
    /// no limit of its own: the run's cover everything in it.
    fn make_leaf(&self) -> Result<()> {
        let enable = REQUIRED_CONTROLLERS.map(|controller| format!("+{controller}"));
        self.write(SUBTREE_CONTROL, &enable.join(" "))?;
        Ok(fs::create_dir(self.leaf())?)
    }

    /// The file a process writes its identifier to in order to join the
    /// sandbox leaf: the engine's own.
    #[must_use]
    pub fn procs(&self) -> PathBuf {
        self.leaf().join(CGROUP_PROCS)
    }

    fn leaf(&self) -> PathBuf {
        self.dir.join(SANDBOX_LEAF)
    }

    /// Kills every process in the cgroup, descendants included.
    ///
    /// # Errors
    /// The kernel refuses the write, as one older than 5.14 does.
    pub fn kill(&self) -> Result<()> {
        self.write(CGROUP_KILL, KILL)
    }

    /// Kills what remains, then removes the cgroup, its leaf first, once its
    /// last process has gone. Blocks while the kernel reaps: call it off an
    /// async runtime.
    ///
    /// # Errors
    /// The kill is refused, or the cgroup is still busy after five seconds, or
    /// the kernel refuses the removal for another reason.
    pub fn remove(mut self) -> Result<()> {
        self.removed = true;
        self.kill()?;
        // `EBUSY` is the kernel saying a process has not finished dying; every
        // other refusal is final. Re-issue `cgroup.kill` on retries in case a
        // process forked concurrently with the first kill.
        let busy = |error: &io::Error| error.kind() == io::ErrorKind::ResourceBusy;
        (|| {
            if let Err(error) = self.remove_dirs() {
                if busy(&error) {
                    let _killed = self.kill();
                }
                return Err(error);
            }
            Ok(())
        })
        .retry(
            ConstantBuilder::default()
                .with_delay(DRAIN_POLL)
                .with_max_times(DRAIN_TRIES),
        )
        .sleep(std::thread::sleep)
        .when(busy)
        .call()
        .map_err(cgroup_left(&self.dir))
    }

    /// Removes the leaf when it exists, then the cgroup: a cgroup with a
    /// child cannot go, and a crash between making the cgroup and its leaf
    /// leaves none.
    fn remove_dirs(&self) -> io::Result<()> {
        match fs::remove_dir(self.leaf()) {
            Ok(()) => {}
            Err(missing) if missing.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::remove_dir(&self.dir)
    }

    fn write(&self, file: &'static str, value: &str) -> Result<()> {
        fs::write(self.dir.join(file), value).map_err(cgroup(file))
    }
}

impl Drop for RunCgroup {
    fn drop(&mut self) {
        if self.removed {
            return;
        }
        let _killed = self.kill();
        if let Err(leftover) = self.remove_dirs()
            && leftover.kind() != io::ErrorKind::NotFound
        {
            let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
            let reason = leftover.to_string();
            let event = EVENT_CGROUP_LEFT;
            tracing::warn!(
                error_code,
                reason,
                event,
                "a dropped cgroup could not be removed"
            );
        }
    }
}

#[cfg(test)]
mod tests;
