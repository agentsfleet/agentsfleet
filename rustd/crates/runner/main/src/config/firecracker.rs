//! The `[firecracker]` section: where our Firecracker engine's programs and
//! guest artifacts live on this host, where its jail users start, how far it
//! overcommits memory and disk, the memory each monitor holds beside its
//! guest's, and how many microVMs it boots ahead of their runs.

use std::path::PathBuf;
use std::time::Duration;

use afr_engine_firecracker::{
    Binaries, DISK_OVERCOMMIT, FIRST_JAIL_ID, FirecrackerTuning, MEMORY_OVERCOMMIT, MKE2FS_PATH,
    MONITOR_OVERHEAD_BYTES, TOOLBOX_KEEP_RELEASES, WARM_POOL, WRITE_CACHE_BYTES,
};
use garde::Validate;
use serde::Deserialize;

use super::tuning::{EgressTuning, GuestTuning, SandboxTuning};

/// The last first jail user and group the range still fits under: one id per
/// worker plus warm-pool slot follows it, and `(uid_t) -1` means "no change"
/// to every identity call, so the range stops below it.
const FIRST_JAIL_ID_CEILING: u32 = u32::MAX - 1 - af_core::limits::MAX_WORKERS;
/// At most one pre-booted warm microVM per maximum worker slot.
const WARM_POOL_MAX: u32 = af_core::limits::MAX_WORKERS;
/// One mebibyte.
const MIB: u64 = 1024 * 1024;

/// The programs every microVM boot runs, and its jail users.
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct FirecrackerSection {
    /// The virtual machine monitor.
    #[garde(skip)]
    pub firecracker: PathBuf,
    /// The jailer that starts each monitor in a jail of its own.
    #[garde(skip)]
    pub jailer: PathBuf,
    /// The guest kernel.
    #[garde(skip)]
    pub kernel: PathBuf,
    /// The guest's initial file system, whose `/init` is this binary.
    #[garde(skip)]
    pub initrd: PathBuf,
    /// Host `mke2fs` binary path used to format workspace ext4 images.
    #[garde(skip)]
    pub mke2fs: PathBuf,
    /// Newest verified toolbox releases kept mounted for rollback.
    #[garde(range(min = 1, max = 32))]
    pub toolbox_keep_releases: usize,
    /// The first jail user and group; one per running microVM and warm slot follows it.
    /// Never 0: that jail's monitor would run as root, and no jail holds root.
    #[garde(range(min = 1, max = FIRST_JAIL_ID_CEILING.saturating_sub(self.warm_pool)))]
    pub first_jail_id: u32,
    /// How many times its available memory the host admits in guest memory.
    #[garde(range(min = 1))]
    pub memory_overcommit: u32,
    /// How many times the free space under its state directory the host
    /// admits in workspace disks.
    #[garde(range(min = 1))]
    pub disk_overcommit: u32,
    /// The microVMs booted ahead of their runs; 0 runs all cold. Each holds its
    /// share of the admission bound while it waits.
    #[garde(range(max = WARM_POOL_MAX))]
    pub warm_pool: u32,
    /// Initial retry backoff in milliseconds after a failed warm-pool start.
    #[garde(range(min = 1, max = self.warm_pool_retry_max_seconds.saturating_mul(1_000)))]
    pub warm_pool_retry_min_ms: u64,
    /// Maximum retry backoff in seconds between failed warm-pool starts.
    #[garde(range(min = 1, max = 3_600))]
    pub warm_pool_retry_max_seconds: u64,
    /// What admission reserves for each monitor beyond its guest's memory,
    /// and where the monitor's cgroup throttles above it.
    #[garde(range(min = 1))]
    pub monitor_overhead_mib: u64,
    /// How far each monitor's cgroup cap sits above its throttle, for the
    /// host's cache of the guest's unsaved disk writes.
    #[garde(range(min = 1))]
    pub write_cache_mib: u64,
}

impl Default for FirecrackerSection {
    fn default() -> Self {
        let Binaries {
            firecracker,
            jailer,
            kernel,
            initrd,
        } = Binaries::default();
        Self {
            firecracker,
            jailer,
            kernel,
            initrd,
            mke2fs: MKE2FS_PATH.into(),
            toolbox_keep_releases: TOOLBOX_KEEP_RELEASES,
            first_jail_id: FIRST_JAIL_ID,
            memory_overcommit: MEMORY_OVERCOMMIT,
            disk_overcommit: DISK_OVERCOMMIT,
            warm_pool: WARM_POOL,
            warm_pool_retry_min_ms: u64::try_from(
                afr_engine::WARM_POOL_RETRY_MIN_DELAY.as_millis(),
            )
            .unwrap_or(u64::MAX),
            warm_pool_retry_max_seconds: afr_engine::WARM_POOL_RETRY_MAX_DELAY.as_secs(),
            monitor_overhead_mib: MONITOR_OVERHEAD_BYTES / MIB,
            write_cache_mib: WRITE_CACHE_BYTES / MIB,
        }
    }
}

impl FirecrackerSection {
    /// How the engine starts and paces every microVM: these programs, paced
    /// and granted as `sandbox` says, each guest agent serving `sizes`.
    pub(super) fn tuning(
        &self,
        sandbox: &SandboxTuning,
        egress: &EgressTuning,
        guest: GuestTuning,
        sizes: af_guest_wire::Sizes,
    ) -> FirecrackerTuning {
        FirecrackerTuning {
            binaries: Binaries {
                firecracker: self.firecracker.clone(),
                jailer: self.jailer.clone(),
                kernel: self.kernel.clone(),
                initrd: self.initrd.clone(),
            },
            mke2fs: self.mke2fs.clone(),
            toolbox_keep_releases: self.toolbox_keep_releases,
            host_subnet: egress.host_subnet(),
            shared_memory_share: sandbox.shared_memory_share,
            guest_call_timeout: Duration::from_secs(guest.call_timeout_seconds),
            first_jail_id: self.first_jail_id,
            ready_timeout: sandbox.ready_timeout(),
            io_bytes_per_second: sandbox.io_bytes_per_second(),
            sizes,
            limits: sandbox.limits(),
            memory_overcommit: self.memory_overcommit,
            disk_overcommit: self.disk_overcommit,
            monitor_overhead_bytes: self.monitor_overhead_mib.saturating_mul(MIB),
            write_cache_bytes: self.write_cache_mib.saturating_mul(MIB),
            warm_pool: self.warm_pool,
        }
    }

    /// The microVMs booted ahead of their runs.
    pub(super) fn warm_pool(&self) -> usize {
        usize::try_from(self.warm_pool).unwrap_or(usize::MAX)
    }

    /// Warm-pool failed-start retry `(min, max)` backoff bounds.
    pub(super) const fn warm_pool_retry(&self) -> (Duration, Duration) {
        (
            Duration::from_millis(self.warm_pool_retry_min_ms),
            Duration::from_secs(self.warm_pool_retry_max_seconds),
        )
    }
}
