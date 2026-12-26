//! The runner's numeric settings, one section per system.
//!
//! Each default is the value the code ran with before the setting existed.
//! Every count, size and timeout refuses zero; a pair whose order matters
//! refuses its wrong order; a value a fixed bound elsewhere cannot follow
//! refuses past that bound.

mod links;
mod sandbox;
mod tools;

use std::time::Duration;

pub(super) use links::{DaemonTuning, EgressTuning, ProviderTuning};
pub(super) use sandbox::SandboxTuning;
pub(super) use tools::{GuestTuning, ToolsTuning, carries_a_read, sizes};

/// One mebibyte.
const MIB: u64 = 1024 * 1024;

/// One kibibyte.
const KIB: usize = 1024;

/// One mebibyte, as a size in memory.
const MIB_USIZE: usize = KIB * KIB;

/// The longest timeout a command may run under: tokio's timer holds no longer
/// a sleep than `2^31 - 1` milliseconds. The run's heartbeat does not bound it,
/// because the supervisor renews the heartbeat while a tool call runs.
const SHELL_TIMEOUT_SECONDS_MAX: u64 = guffbolt::tools::process::oneshot::TIMEOUT_MAX.as_secs();

/// Room is never made from the most recently used shell processes, so a cap
/// at or below their count would not hold.
const SHELL_PROCESSES_MIN: usize = guffbolt::tools::process::sessions::SESSIONS_PROTECTED + 1;

/// The daemon opens no subagent below this depth, and a restore checks a
/// checkpoint's children against it.
const SUBAGENT_DEPTH_MAX: u8 = afr_agent::RunLimits::DEFAULT.caps.depth;

/// One live-tail batch in flight and one queued.
const ACTIVITY_BATCHES_MIN: usize = 2;

/// The shortest frame a full directory listing still fits in.
const FRAME_MIB_MIN: usize = af_guest_wire::Sizes::LISTING_BYTES / MIB_USIZE + 1;

/// The most processor share one microVM takes: Firecracker's 32 virtual
/// CPUs, past which its machine configuration refuses.
const CPU_MILLICORES_MAX: u32 = afr_engine_firecracker::MAX_CPU_MILLIS;

/// The highest process cap a cgroup's `pids.max` takes: the kernel's
/// `PID_MAX_LIMIT` on a 64-bit build, four mebi-processes
/// (`include/linux/threads.h`), past which the write answers `EINVAL`.
// limit: RN04
const PIDS_MAX_MAX: u32 = 4 * 1024 * 1024;

/// The supervisor's bounds: its daemon link, its decision calls and what
/// every sandbox enforces.
pub(super) fn supervisor(
    sandbox: &SandboxTuning,
    provider: &ProviderTuning,
    daemon: &DaemonTuning,
) -> afr_supervisor::config::Tuning {
    afr_supervisor::config::Tuning {
        call_timeout: Duration::from_secs(daemon.call_timeout_seconds),
        activity_batches_held: daemon.max_activity_batches_held,
        activity_batch_bytes: daemon.max_activity_batch_kib.saturating_mul(KIB),
        decision: provider.decision(),
        limits: sandbox.limits(),
        park_resume_timeout: sandbox.park_resume_timeout(),
        shutdown_grace: afr_supervisor::config::Tuning::DEFAULT.shutdown_grace,
    }
}
