//! What a run's tools may do, and the guest agent link they share.

use std::time::Duration;

use garde::Validate;
use serde::Deserialize;

use super::{FRAME_MIB_MIN, KIB, MIB, MIB_USIZE, SHELL_TIMEOUT_SECONDS_MAX, SUBAGENT_DEPTH_MAX};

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
    /// Default wait for `exec_command` / `write_stdin` when the model omits `yield_time_ms`.
    #[garde(range(min = self.min_command_output_wait_ms, max = self.max_command_output_wait_ms))]
    pub default_command_yield_ms: u64,
    /// Shortest wait for an empty `write_stdin` poll.
    #[garde(range(min = 1, max = self.max_command_output_wait_ms))]
    pub min_empty_stdin_wait_ms: u64,
    /// Interactive shell processes one run may keep open.
    #[garde(range(min = self.protected_shell_processes.saturating_add(1)))]
    pub max_shell_processes_per_run: usize,
    /// Most recently used shell processes protected from LRU eviction.
    #[garde(range(min = 1, max = self.max_shell_processes_per_run.saturating_sub(1)))]
    pub protected_shell_processes: usize,
    /// Default command output byte budget when the model omits `max_output_tokens`.
    #[garde(range(min = 1))]
    pub default_command_output_bytes: usize,
    /// Hard output ceiling in bytes for `web_fetch`.
    #[garde(range(min = 1))]
    pub web_fetch_max_bytes: usize,
    /// Lines a file read returns when the model names no limit.
    #[garde(range(min = 1))]
    pub default_file_read_lines: usize,
    /// Default match cap for `grep`.
    #[garde(range(min = 1))]
    pub default_grep_matches: usize,
    /// Per-line character truncation cap for `grep`.
    #[garde(range(min = 1))]
    pub default_grep_line_chars: usize,
    /// Default entry cap for `ls`.
    #[garde(range(min = 1))]
    pub default_ls_entries: usize,
    /// Default path cap for `find`.
    #[garde(range(min = 1))]
    pub default_find_entries: usize,
    /// Larger images are scaled down to this before the model sees them.
    #[garde(range(min = 1))]
    pub max_image_dimension_px: u32,
    /// Largest image sent to the model after scaling.
    #[garde(range(min = 1))]
    pub max_image_mib: u64,
    /// Longest a sleep may wait.
    #[garde(range(min = 1))]
    pub max_sleep_hours: u64,
    /// Default `wait_agent` wait when the model omits `timeout_ms`.
    #[garde(range(min = 1, max = self.max_subagent_wait_seconds))]
    pub default_subagent_wait_seconds: u64,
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
    /// Browser readiness, navigation, and reap deadline in seconds.
    #[garde(range(min = 1, max = 600))]
    pub browser_timeout_seconds: u64,
    /// Accessibility snapshot truncation ceiling in bytes.
    #[garde(range(min = 1))]
    pub browser_snapshot_max_bytes: usize,
    /// Maximum `propose_change` validation timeout in seconds.
    #[garde(range(min = 1, max = 3_600))]
    pub max_validation_timeout_seconds: u32,
    /// Timeout in seconds for `propose_change` candidate tree snapshots.
    #[garde(range(min = 1, max = 600))]
    pub candidate_snapshot_timeout_seconds: u64,
    /// Maximum retained validation command output in KiB.
    #[garde(range(min = 1, max = 1_024))]
    pub validation_output_max_kib: usize,
}

/// Whole milliseconds in `duration`, which is far below `u64::MAX` of them.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl Default for ToolsTuning {
    fn default() -> Self {
        let run = afr_agent::RunLimits::DEFAULT;
        let tools = run.tools;
        let pub_limits = run.publication;
        Self {
            default_shell_timeout_seconds: tools.default_timeout.as_secs(),
            min_command_output_wait_ms: millis(tools.min_yield),
            max_command_output_wait_ms: millis(tools.max_yield),
            default_command_yield_ms: millis(tools.default_yield),
            min_empty_stdin_wait_ms: millis(tools.min_empty_stdin_yield),
            max_shell_processes_per_run: run.max_sessions,
            protected_shell_processes: tools.protected_sessions,
            default_command_output_bytes: tools.default_output_bytes,
            web_fetch_max_bytes: tools.web_fetch_max_bytes,
            default_file_read_lines: tools.default_read_lines,
            default_grep_matches: tools.default_grep_matches,
            default_grep_line_chars: tools.default_grep_line_chars,
            default_ls_entries: tools.default_ls_entries,
            default_find_entries: tools.default_find_entries,
            max_image_dimension_px: tools.max_image_dimension,
            max_image_mib: tools.max_image_bytes / MIB,
            max_sleep_hours: tools.max_sleep.as_secs() / 3600,
            default_subagent_wait_seconds: tools.default_wait.as_secs(),
            max_subagent_wait_seconds: tools.max_wait.as_secs(),
            max_open_subagents: run.caps.open,
            max_subagent_depth: run.caps.depth,
            max_file_read_mib: run.sizes.max_read_bytes / MIB,
            output_edge_kib: run.sizes.edge_bytes / KIB,
            browser_timeout_seconds: afr_supervisor::config::BROWSER_TIMEOUT.as_secs(),
            browser_snapshot_max_bytes: afr_supervisor::config::BROWSER_SNAPSHOT_MAX_BYTES,
            max_validation_timeout_seconds: pub_limits.max_validation_timeout_seconds,
            candidate_snapshot_timeout_seconds: pub_limits.candidate_snapshot_timeout.as_secs(),
            validation_output_max_kib: pub_limits.validation_output_max_bytes / KIB,
        }
    }
}

impl ToolsTuning {
    /// What the agent loop holds every run to, its guest agent holding to
    /// `sizes`.
    pub(in crate::config) fn run_limits(
        &self,
        sizes: af_guest_wire::Sizes,
        context: afr_agent::ContextLimits,
        evidence: afr_agent::EvidenceLimits,
    ) -> afr_agent::RunLimits {
        afr_agent::RunLimits {
            tools: guffbolt::tools::Limits {
                default_timeout: Duration::from_secs(self.default_shell_timeout_seconds),
                min_yield: Duration::from_millis(self.min_command_output_wait_ms),
                max_yield: Duration::from_millis(self.max_command_output_wait_ms),
                default_yield: Duration::from_millis(self.default_command_yield_ms),
                min_empty_stdin_yield: Duration::from_millis(self.min_empty_stdin_wait_ms),
                protected_sessions: self.protected_shell_processes,
                default_output_bytes: self.default_command_output_bytes,
                web_fetch_max_bytes: self.web_fetch_max_bytes,
                default_read_lines: self.default_file_read_lines,
                default_grep_matches: self.default_grep_matches,
                default_grep_line_chars: self.default_grep_line_chars,
                default_ls_entries: self.default_ls_entries,
                default_find_entries: self.default_find_entries,
                max_image_dimension: self.max_image_dimension_px,
                max_image_bytes: self.max_image_mib.saturating_mul(MIB),
                max_sleep: Duration::from_hours(self.max_sleep_hours),
                default_wait: Duration::from_secs(self.default_subagent_wait_seconds),
                max_wait: Duration::from_secs(self.max_subagent_wait_seconds),
                mcp_call_timeout: guffbolt::tools::Limits::DEFAULT.mcp_call_timeout,
            },
            max_sessions: self.max_shell_processes_per_run,
            caps: guffbolt::agents::Caps {
                depth: self.max_subagent_depth,
                open: self.max_open_subagents,
            },
            sizes,
            context,
            evidence,
            publication: afr_agent::PublicationLimits {
                max_validation_timeout_seconds: self.max_validation_timeout_seconds,
                candidate_snapshot_timeout: Duration::from_secs(
                    self.candidate_snapshot_timeout_seconds,
                ),
                validation_output_max_bytes: self.validation_output_max_kib.saturating_mul(KIB),
            },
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
    /// Per-RPC deadline in seconds for every host-to-guest agent call.
    #[garde(range(min = 1, max = 600))]
    pub call_timeout_seconds: u64,
}

impl Default for GuestTuning {
    fn default() -> Self {
        Self {
            max_frame_mib: af_guest_wire::Sizes::DEFAULT.max_frame_bytes / MIB_USIZE,
            call_timeout_seconds: afr_engine_firecracker::GUEST_CALL_TIMEOUT.as_secs(),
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
