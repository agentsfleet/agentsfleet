//! The box each run executes in.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

use super::{CPU_MILLICORES_MAX, MIB, PIDS_MAX_MAX};

/// The box each run executes in.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct SandboxTuning {
    /// Memory one run may use.
    #[garde(range(min = 1))]
    pub memory_mib: u64,
    /// Disk one run may use.
    #[garde(range(min = 1))]
    pub disk_mib: u64,
    /// Disk read and write speed one run may use.
    #[garde(range(min = 1))]
    pub io_mib_per_second: u64,
    /// How long a new sandbox may take to start.
    #[garde(range(min = 1))]
    pub ready_timeout_seconds: u64,
    /// Processor share one run may use, in thousandths of a core.
    #[garde(range(min = 1, max = CPU_MILLICORES_MAX))]
    pub cpu_millicores: u32,
    /// Processes and threads one run's tenant processes may hold at once.
    #[garde(range(min = 1, max = PIDS_MAX_MAX))]
    pub pids_max: u32,
    /// How long a resumed parked sandbox's guest agent has to answer before the
    /// park is given up for a fresh sandbox.
    #[garde(range(min = 1))]
    pub park_resume_timeout_seconds: u64,
    /// How long an answered turn waits for a parallel sandbox build so it can park.
    #[garde(range(min = 1, max = 600))]
    pub build_after_answer_timeout_seconds: u64,
    /// Free worker slots preserved ahead of parked sandboxes (`0` lets 1-worker hosts park).
    #[garde(range(max = 64))]
    pub park_free_worker_reserve: usize,
    /// Share divisor of guest memory allocated to `/dev/shm` (`memory / share`).
    #[garde(range(min = 1, max = 64))]
    pub shared_memory_share: u64,
}

impl Default for SandboxTuning {
    fn default() -> Self {
        let limits = afr_engine::Limits::DEFAULT;
        let tuning = afr_supervisor::config::Tuning::DEFAULT;
        Self {
            memory_mib: limits.memory_bytes / MIB,
            disk_mib: limits.disk_bytes / MIB,
            io_mib_per_second: afr_cgroup::DEFAULT_IO_BYTES_PER_SECOND / MIB,
            ready_timeout_seconds: afr_engine::DEFAULT_READY_TIMEOUT.as_secs(),
            cpu_millicores: limits.cpu_millis,
            pids_max: limits.pids,
            park_resume_timeout_seconds: afr_supervisor::config::PARK_RESUME_TIMEOUT.as_secs(),
            build_after_answer_timeout_seconds: tuning.build_after_answer_timeout.as_secs(),
            park_free_worker_reserve: tuning.park_free_worker_reserve,
            shared_memory_share: afr_engine::SHARED_MEMORY_SHARE,
        }
    }
}

impl SandboxTuning {
    /// What every run's sandbox enforces.
    pub(in crate::config) fn limits(&self) -> afr_engine::Limits {
        afr_engine::Limits {
            memory_bytes: self.memory_mib.saturating_mul(MIB),
            cpu_millis: self.cpu_millicores,
            pids: self.pids_max,
            disk_bytes: self.disk_mib.saturating_mul(MIB),
        }
    }

    /// How long a resumed parked sandbox's guest agent has to answer.
    pub(in crate::config) const fn park_resume_timeout(&self) -> Duration {
        Duration::from_secs(self.park_resume_timeout_seconds)
    }

    /// How long a new sandbox may take to answer before its run is refused.
    pub(in crate::config) const fn ready_timeout(&self) -> Duration {
        Duration::from_secs(self.ready_timeout_seconds)
    }

    /// Disk bytes a run's sandbox may read, and write, per second.
    pub(in crate::config) const fn io_bytes_per_second(&self) -> u64 {
        self.io_mib_per_second.saturating_mul(MIB)
    }
}
