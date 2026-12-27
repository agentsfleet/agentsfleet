//! The runner's numeric settings, one section per system.
//!
//! Each default is the value the code ran with before the setting existed.
//! Every count, size and timeout refuses zero; a pair whose order matters
//! refuses its wrong order; a value a fixed bound elsewhere cannot follow
//! refuses past that bound.

mod links;
mod sandbox;
mod tools;

pub(super) use links::ProviderTuning;
pub(super) use sandbox::SandboxTuning;
pub(super) use tools::{GuestTuning, ToolsTuning, carries_a_read, sizes};

/// One mebibyte.
const MIB: u64 = 1024 * 1024;

/// One kibibyte.
const KIB: usize = 1024;

/// One mebibyte, as a size in memory.
const MIB_USIZE: usize = KIB * KIB;

/// Room is never made from the most recently used shell processes, so a cap
/// at or below their count would not hold.
const SHELL_PROCESSES_MIN: usize = guffbolt::tools::process::sessions::SESSIONS_PROTECTED + 1;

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

/// The supervisor's bounds: its decision calls and what every sandbox
/// enforces.
pub(super) fn supervisor(
    sandbox: &SandboxTuning,
    provider: &ProviderTuning,
) -> afr_supervisor::config::Tuning {
    afr_supervisor::config::Tuning {
        decision: provider.decision(),
        limits: sandbox.limits(),
        ..afr_supervisor::config::Tuning::DEFAULT
    }
}
