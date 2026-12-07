//! The sections every run touches: list paging, the runner link, turns and
//! their checkpoints, the context window and the price book.

use garde::Validate;
use serde::Deserialize;

use super::{DAY, MILLISECOND, MINUTE, SECOND, count, whole};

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
    /// Initial wait between two repairs of the daemon's bus subscriptions, in ms.
    #[garde(range(min = 1, max = self.max_subscription_repair_backoff_seconds.saturating_mul(1_000)))]
    pub subscription_repair_min_backoff_ms: u32,
    /// Longest wait between two repairs of the daemon's bus subscriptions.
    #[garde(range(min = 1))]
    pub max_subscription_repair_backoff_seconds: u32,
    /// Initial backoff re-opening a runner's NATS command subscription, in ms.
    #[garde(range(min = 1, max = self.command_resubscribe_max_backoff_seconds.saturating_mul(1_000)))]
    pub command_resubscribe_min_backoff_ms: u32,
    /// Longest backoff re-opening a runner's NATS command subscription.
    #[garde(range(min = 1))]
    pub command_resubscribe_max_backoff_seconds: u32,
    /// Maximum concurrent per-run fallback renewals per renewal batch.
    #[garde(range(min = 1))]
    pub fallback_renewals_in_flight: usize,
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
        let recovery = afd_gateway::RecoverySettings::default();
        let limits = afd_fleet::run::RunLimits::default();
        Self {
            max_message_mib: MESSAGE_MIB_MAX,
            max_control_message_mib: CONTROL_MESSAGE_MIB_MAX,
            turns_per_assignment_pass: limits.assign_batch_size,
            subscription_repair_min_backoff_ms: whole(recovery.min_repair_backoff, MILLISECOND),
            max_subscription_repair_backoff_seconds: whole(recovery.max_repair_backoff, SECOND),
            command_resubscribe_min_backoff_ms: whole(
                recovery.command_resubscribe_min_backoff,
                MILLISECOND,
            ),
            command_resubscribe_max_backoff_seconds: whole(
                recovery.command_resubscribe_max_backoff,
                SECOND,
            ),
            fallback_renewals_in_flight: limits.fallback_renewals_in_flight,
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
    /// Turns admitted between backlog resamples; unset scales to `min(1000, max_queued_turns)`.
    #[garde(range(min = 1, max = self.max_queued_turns))]
    pub backlog_sample_every_turns: Option<u64>,
    /// Backlog count cache staleness while admitting turns, in seconds.
    #[garde(range(min = 1))]
    pub backlog_sample_interval_seconds: u32,
    /// Backlog count cache staleness while refusing at ceiling, in milliseconds.
    #[garde(range(min = 1))]
    pub backlog_refusing_sample_interval_ms: u32,
    /// Earlier turns read per page when a run is given its chat history.
    #[garde(range(min = 1))]
    pub history_turns_per_page: u32,
    /// Turn checkpoints stored in R2.
    #[garde(dive)]
    pub checkpoints: TurnCheckpointTuning,
}

impl Default for TurnsTuning {
    fn default() -> Self {
        let budgets = afd_turns::Budgets::default();
        Self {
            max_runs_per_turn: afd_fleet::run::RunLimits::default().max_runs_per_turn,
            max_queued_turns: budgets.deployment_backlog,
            backlog_sample_every_turns: None,
            backlog_sample_interval_seconds: whole(budgets.sampling.sample_interval, SECOND),
            backlog_refusing_sample_interval_ms: whole(
                budgets.sampling.refusing_interval,
                MILLISECOND,
            ),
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
    /// Ready turn-checkpoint generations kept per turn (at least 2 so the live
    /// head remains pinned while a replacement commits).
    #[garde(range(min = 2))]
    pub keep_generations: u32,
    /// Presigned upload/download URL TTL ceiling for turn checkpoints.
    #[garde(range(min = 1))]
    pub link_ttl_minutes: u32,
    /// Turn-checkpoint owner rows scanned per maintenance pass.
    #[garde(range(min = 1))]
    pub maintenance_page_size: u32,
}

impl Default for TurnCheckpointTuning {
    fn default() -> Self {
        let limits = afd_fleet::run::RunLimits::default().turn_checkpoints;
        Self {
            retention_days: whole(limits.retention, DAY),
            transfer_window_minutes: whole(limits.transfer_window, MINUTE),
            restore_pin_minutes: whole(limits.restore_pin, MINUTE),
            orphan_after_minutes: whole(limits.orphan_after, MINUTE),
            keep_generations: count(limits.keep_generations),
            link_ttl_minutes: whole(limits.link_ttl, MINUTE),
            maintenance_page_size: count(limits.maintenance_page_size),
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
    /// How many turns pass between memory checkpoints.
    #[garde(range(min = 1))]
    pub memory_checkpoint_every: u32,
    /// Context fill percentage at which a stage compacts (1..=90).
    #[garde(range(min = 1, max = 90))]
    pub stage_chunk_threshold_percent: u8,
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
            memory_checkpoint_every: windows.memory_checkpoint_every,
            stage_chunk_threshold_percent: windows.stage_chunk_threshold_percent,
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
    /// Per-second compute runtime billing rate, in nanodollars.
    #[garde(range(min = 0))]
    pub run_nanos_per_sec: i64,
    /// Pre-run wallet admission floor input token count.
    #[garde(range(min = 1))]
    pub estimate_floor_input_tokens: u32,
    /// Pre-run wallet admission floor output token count.
    #[garde(range(min = 1))]
    pub estimate_floor_output_tokens: u32,
    /// One-time starter credit granted to new tenants at signup, in nanodollars.
    #[garde(range(min = 0))]
    pub starter_credit_nanodollars: i64,
}

impl Default for BillingTuning {
    fn default() -> Self {
        let limits = afd_fleet::run::RunLimits::default();
        Self {
            price_book_cache_count: limits.price_book_cache_count,
            run_nanos_per_sec: limits.billing_rates.run_nanos_per_sec,
            estimate_floor_input_tokens: limits.billing_rates.estimate_floor_input_tokens,
            estimate_floor_output_tokens: limits.billing_rates.estimate_floor_output_tokens,
            starter_credit_nanodollars: afd_tenant::signup::STARTER_CREDIT_NANOS,
        }
    }
}
