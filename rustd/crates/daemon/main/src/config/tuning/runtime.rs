//! The sections every run touches: list paging, the runner link, turns and
//! their checkpoints, the context window and the price book.

use garde::Validate;
use serde::Deserialize;

use super::{DAY, MINUTE, SECOND, count, whole};

/// List reads.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_field_names,
    reason = "the fields are the approved file's key names"
)]
pub(crate) struct ApiTuning {
    /// Rows a list returns when the caller names no size.
    #[garde(range(min = 1, max = self.max_page_size))]
    pub default_page_size: u32,
    /// Most rows any list returns at once.
    #[garde(range(min = 1))]
    pub max_page_size: u32,
    /// Messages a fleet's chat returns when the caller names no size.
    #[garde(range(min = 1, max = self.max_thread_page_size))]
    pub default_thread_page_size: u32,
    /// Most messages a fleet's chat returns at once.
    #[garde(range(min = 1))]
    pub max_thread_page_size: u32,
}

impl Default for ApiTuning {
    fn default() -> Self {
        let pages = afd_http::paging::Pages::default();
        Self {
            default_page_size: pages.list.default_rows(),
            max_page_size: pages.list.max(),
            default_thread_page_size: pages.thread.default_rows(),
            max_thread_page_size: pages.thread.max(),
        }
    }
}

/// The link between the daemon and runners.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RunnersTuning {
    /// Largest message on the runner link; sent to runners when they connect.
    #[garde(range(min = 1, max = MESSAGE_MIB_MAX))]
    pub max_message_mib: u32,
    /// Largest control message on the runner link; sent to runners when they connect.
    #[garde(range(min = 1, max = CONTROL_MESSAGE_MIB_MAX))]
    pub max_control_message_mib: u32,
    /// Waiting turns considered per assignment pass.
    #[garde(range(min = 1))]
    pub turns_per_assignment_pass: usize,
    /// Concurrent per-run fallback renewals inside one renewal frame.
    #[garde(range(min = 1))]
    pub fallback_renewals_in_flight: usize,
    /// Longest wait between two repairs of the daemon's bus subscriptions.
    #[garde(range(min = 1))]
    pub max_subscription_repair_backoff_seconds: u32,
}

/// The runner link's framing holds no larger message than this.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a frame ceiling in MiB is far below u32::MAX"
)]
const MESSAGE_MIB_MAX: u32 = (af_wire::protocol::MESSAGE_BYTES_MAX / afd_http::body::MIB) as u32;

/// The control stream's memory pool holds no larger message than this.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a frame ceiling in MiB is far below u32::MAX"
)]
const CONTROL_MESSAGE_MIB_MAX: u32 =
    (af_wire::protocol::CONTROL_MESSAGE_BYTES_MAX / afd_http::body::MIB) as u32;

impl Default for RunnersTuning {
    fn default() -> Self {
        Self {
            max_message_mib: MESSAGE_MIB_MAX,
            max_control_message_mib: CONTROL_MESSAGE_MIB_MAX,
            turns_per_assignment_pass: afd_fleet::run::RunLimits::default().assign_batch_size,
            fallback_renewals_in_flight: afd_fleet::run::RunLimits::default()
                .fallback_renewals_in_flight,
            max_subscription_repair_backoff_seconds: whole(
                afd_gateway::RecoverySettings::default().max_repair_backoff,
                SECOND,
            ),
        }
    }
}

/// Queued and running turns.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TurnsTuning {
    /// After this many runs a turn fails.
    #[garde(range(min = 1))]
    pub max_runs_per_turn: u32,
    /// Queued turns across the deployment; past this new messages are refused.
    #[garde(range(min = 1))]
    pub max_queued_turns: u64,
    /// Earlier turns read per page when a run is given its chat history.
    #[garde(range(min = 1))]
    pub history_turns_per_page: u32,
    /// Turn checkpoints stored in R2.
    #[garde(dive)]
    pub checkpoints: TurnCheckpointTuning,
}

impl Default for TurnsTuning {
    fn default() -> Self {
        Self {
            max_runs_per_turn: afd_fleet::run::RunLimits::default().max_runs_per_turn,
            max_queued_turns: afd_turns::Budgets::default().deployment_backlog,
            history_turns_per_page: count(afd_fleet::run::history::HISTORY_PAGE_TURNS),
            checkpoints: TurnCheckpointTuning::default(),
        }
    }
}

/// Turn checkpoints stored in R2.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TurnCheckpointTuning {
    /// A settled turn's checkpoint is deleted after this.
    #[garde(range(min = 1))]
    pub retention_days: u32,
    /// How long a checkpoint's uploads or restore may run in total.
    #[garde(range(min = 1))]
    pub transfer_window_minutes: u32,
    /// A checkpoint being restored cannot be deleted during this window.
    #[garde(range(min = 1))]
    pub restore_pin_minutes: u32,
    /// An upload never committed is deletable after this.
    #[garde(range(min = 1))]
    pub orphan_after_minutes: u32,
}

impl Default for TurnCheckpointTuning {
    fn default() -> Self {
        let limits = afd_fleet::run::RunLimits::default().turn_checkpoints;
        Self {
            retention_days: whole(limits.retention, DAY),
            transfer_window_minutes: whole(limits.transfer_window, MINUTE),
            restore_pin_minutes: whole(limits.restore_pin, MINUTE),
            orphan_after_minutes: whole(limits.orphan_after, MINUTE),
        }
    }
}

/// How much tool history a run keeps in its context.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ContextTuning {
    /// A model with a window at or below this uses the small tool window.
    #[garde(range(min = 1, max = self.large_model_min_tokens.saturating_sub(1)))]
    pub small_model_max_tokens: u32,
    /// A model with a window at or above this uses the large tool window.
    #[garde(range(min = 1))]
    pub large_model_min_tokens: u32,
    /// Recent tool calls kept for a small model.
    #[garde(range(min = 1))]
    pub small_tool_window_count: u32,
    /// Recent tool calls kept for a model in between.
    #[garde(range(min = 1))]
    pub default_tool_window_count: u32,
    /// Recent tool calls kept for a large model.
    #[garde(range(min = 1))]
    pub large_tool_window_count: u32,
}

impl Default for ContextTuning {
    fn default() -> Self {
        let windows = afd_gate::policy::context::ToolWindows::default();
        Self {
            small_model_max_tokens: windows.small_model_max_tokens,
            large_model_min_tokens: windows.large_model_min_tokens,
            small_tool_window_count: windows.small,
            default_tool_window_count: windows.default,
            large_tool_window_count: windows.large,
        }
    }
}

/// Money.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct BillingTuning {
    /// Model prices kept in memory for metering runs.
    #[garde(range(min = 1))]
    pub price_book_cache_count: u64,
}

impl Default for BillingTuning {
    fn default() -> Self {
        Self {
            price_book_cache_count: afd_fleet::run::RunLimits::default().price_book_cache_count,
        }
    }
}
