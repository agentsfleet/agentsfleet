//! What a run's tools may do, and the guest agent link they share.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

use super::{
    FRAME_MIB_MIN, KIB, MIB, MIB_USIZE, SHELL_PROCESSES_MIN, SHELL_TIMEOUT_SECONDS_MAX,
    SUBAGENT_DEPTH_MAX,
};

/// What a run's tools may do.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct ToolsTuning {
    /// How long a shell command runs when the model names no timeout.
    #[garde(range(min = 1, max = SHELL_TIMEOUT_SECONDS_MAX))]
    pub default_shell_timeout_seconds: u64,
    /// Shortest wait for a running command's output.
    #[garde(range(min = 1, max = self.max_command_output_wait_ms))]
    pub min_command_output_wait_ms: u64,
    /// Longest wait for a running command's output.
    #[garde(range(min = 1))]
    pub max_command_output_wait_ms: u64,
    /// Interactive shell processes one run may keep open.
    #[garde(range(min = SHELL_PROCESSES_MIN))]
    pub max_shell_processes_per_run: usize,
    /// Lines a file read returns when the model names no limit.
    #[garde(range(min = 1))]
    pub default_file_read_lines: usize,
    /// Larger images are scaled down to this before the model sees them.
    #[garde(range(min = 1))]
    pub max_image_dimension_px: u32,
    /// Largest image sent to the model after scaling.
    #[garde(range(min = 1))]
    pub max_image_mib: u64,
    /// Longest a sleep may wait (capped at one year to prevent `Duration::from_hours` overflow).
    #[garde(range(min = 1, max = 8760))]
    pub max_sleep_hours: u64,
    /// Longest a run waits for a subagent.
    #[garde(range(min = 1))]
    pub max_subagent_wait_seconds: u64,
    /// Subagents open at once in one run.
    #[garde(range(min = 1))]
    pub max_open_subagents: usize,
    /// How deep subagents may start their own subagents.
    #[garde(range(min = 1, max = SUBAGENT_DEPTH_MAX))]
    pub max_subagent_depth: u8,
    /// The most of one file a single read carries.
    #[garde(range(min = 1))]
    pub max_file_read_mib: u64,
    /// The most of a command's unread output kept at each end, its head and
    /// its tail.
    #[garde(range(min = 1))]
    pub output_edge_kib: usize,
}

/// Whole milliseconds in `duration`, which is far below `u64::MAX` of them.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl Default for ToolsTuning {
    fn default() -> Self {
        let run = afr_agent::RunLimits::DEFAULT;
        let tools = run.tools;
        Self {
            default_shell_timeout_seconds: tools.default_timeout.as_secs(),
            min_command_output_wait_ms: millis(tools.min_yield),
            max_command_output_wait_ms: millis(tools.max_yield),
            max_shell_processes_per_run: run.max_sessions,
            default_file_read_lines: tools.default_read_lines,
            max_image_dimension_px: tools.max_image_dimension,
            max_image_mib: tools.max_image_bytes / MIB,
            max_sleep_hours: tools.max_sleep.as_secs() / 3600,
            max_subagent_wait_seconds: tools.max_wait.as_secs(),
            max_open_subagents: run.caps.open,
            max_subagent_depth: run.caps.depth,
            max_file_read_mib: run.sizes.max_read_bytes / MIB,
            output_edge_kib: run.sizes.edge_bytes / KIB,
        }
    }
}

impl ToolsTuning {
    /// What the agent loop holds every run to, its guest agent holding to
    /// `sizes`.
    pub(in crate::config) fn run_limits(
        &self,
        sizes: af_guest_wire::Sizes,
    ) -> afr_agent::RunLimits {
        afr_agent::RunLimits {
            tools: guffbolt::tools::Limits {
                default_timeout: Duration::from_secs(self.default_shell_timeout_seconds),
                min_yield: Duration::from_millis(self.min_command_output_wait_ms),
                max_yield: Duration::from_millis(self.max_command_output_wait_ms),
                default_read_lines: self.default_file_read_lines,
                max_image_dimension: self.max_image_dimension_px,
                max_image_bytes: self.max_image_mib.saturating_mul(MIB),
                max_sleep: Duration::from_hours(self.max_sleep_hours),
                max_wait: Duration::from_secs(self.max_subagent_wait_seconds),
            },
            max_sessions: self.max_shell_processes_per_run,
            caps: guffbolt::agents::Caps {
                depth: self.max_subagent_depth,
                open: self.max_open_subagents,
            },
            sizes,
        }
    }
}

/// The link between the runner and each sandbox's guest agent.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct GuestTuning {
    /// The longest message either end reads; a full directory listing must
    /// fit.
    #[garde(range(min = FRAME_MIB_MIN))]
    pub max_frame_mib: usize,
}

impl Default for GuestTuning {
    fn default() -> Self {
        Self {
            max_frame_mib: af_guest_wire::Sizes::DEFAULT.max_frame_bytes / MIB_USIZE,
        }
    }
}

/// Refuses a frame too short to carry one whole read of `read_mib`: base64
/// writes four bytes for every three, and the answer around it needs room.
pub(in crate::config) fn carries_a_read(
    read_mib: u64,
) -> impl FnOnce(&GuestTuning, &()) -> garde::Result {
    move |agent, ()| {
        let frame_mib = u64::try_from(agent.max_frame_mib).unwrap_or(u64::MAX);
        if frame_mib.saturating_mul(3) > read_mib.saturating_mul(4) {
            Ok(())
        } else {
            Err(garde::Error::new(
                "max_frame_mib must exceed four thirds of [tools] max_file_read_mib",
            ))
        }
    }
}

/// What every guest agent link holds to: the read size and output edges
/// `tools` chooses, and the frame `[guest]` chooses. The engine starts each
/// guest agent with them and the tools word their limits by them.
pub(in crate::config) const fn sizes(
    tools: &ToolsTuning,
    guest: GuestTuning,
) -> af_guest_wire::Sizes {
    af_guest_wire::Sizes {
        max_read_bytes: tools.max_file_read_mib.saturating_mul(MIB),
        edge_bytes: tools.output_edge_kib.saturating_mul(KIB),
        max_frame_bytes: guest.max_frame_mib.saturating_mul(MIB_USIZE),
    }
}
