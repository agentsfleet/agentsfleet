//! Durable tasks, their checkpoints and the fleet create replay window.

use garde::Validate;
use serde::Deserialize;

use super::{DAY, HOUR, MINUTE, SECOND, whole};

/// Durable tasks.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DurableTasksTuning {
    /// A task runs in slices of this length; its funds are checked before each.
    #[garde(range(min = 1))]
    pub slice_seconds: u32,
    /// How long one task operation may take.
    #[garde(range(min = 1))]
    pub operation_timeout_seconds: u32,
    /// A finished task's records are kept this long.
    #[garde(range(min = 1))]
    pub terminal_retention_days: u32,
    /// Combined pool-acquire + query deadline for durable-task reads.
    #[garde(range(min = 1))]
    pub read_timeout_seconds: u32,
    /// Task checkpoints stored in R2.
    #[garde(dive)]
    pub checkpoints: DurableTaskCheckpointTuning,
    /// Decision call funding reserve and logical expiry window.
    #[garde(dive)]
    pub decisions: DurableTaskDecisionTuning,
    /// Publication preparation intent deadline window.
    #[garde(dive)]
    pub effects: DurableTaskEffectTuning,
}

impl Default for DurableTasksTuning {
    fn default() -> Self {
        let times = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            slice_seconds: whole(times.slice, SECOND),
            operation_timeout_seconds: whole(times.operation_timeout, SECOND),
            terminal_retention_days: whole(times.terminal_retention, DAY),
            read_timeout_seconds: whole(times.read_timeout, SECOND),
            checkpoints: DurableTaskCheckpointTuning::default(),
            decisions: DurableTaskDecisionTuning::default(),
            effects: DurableTaskEffectTuning::default(),
        }
    }
}

/// `[durable_tasks.decisions]`: decision call reserve and logical expiry.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DurableTaskDecisionTuning {
    /// Funding reserve held per decision call, in nanodollars.
    #[garde(range(min = 0))]
    pub reserve_nanodollars: i64,
    /// Logical expiry window for a decision call reservation, in seconds.
    #[garde(range(min = 1))]
    pub logical_expiry_seconds: u32,
}

impl Default for DurableTaskDecisionTuning {
    fn default() -> Self {
        let times = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            reserve_nanodollars: times.decision_reserve_nanos,
            logical_expiry_seconds: whole(times.decision_logical_expiry, SECOND),
        }
    }
}

/// `[durable_tasks.effects]`: publication preparation intent timeout.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DurableTaskEffectTuning {
    /// Publication preparation intent deadline window, in seconds.
    #[garde(range(min = 1))]
    pub preparation_timeout_seconds: u32,
}

impl Default for DurableTaskEffectTuning {
    fn default() -> Self {
        let times = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            preparation_timeout_seconds: whole(times.effect_preparation_timeout, SECOND),
        }
    }
}

/// Task checkpoints stored in R2.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DurableTaskCheckpointTuning {
    /// Newest checkpoints kept per task.
    #[garde(range(min = 1))]
    pub keep_generations: u32,
    /// How long a runner's presigned upload link stays valid.
    #[garde(range(min = 1))]
    pub upload_link_ttl_minutes: u32,
    /// How long a runner's presigned download link stays valid.
    #[garde(range(min = 1))]
    pub download_link_ttl_minutes: u32,
    /// How long a checkpoint's uploads or restore may run in total.
    #[garde(range(min = 1))]
    pub transfer_window_minutes: u32,
    /// A checkpoint being restored cannot be deleted during this window.
    #[garde(range(min = 1))]
    pub restore_pin_minutes: u32,
    /// An upload never committed is deletable after this.
    #[garde(range(min = 1))]
    pub orphan_after_minutes: u32,
    /// Objects deleted per storage call.
    #[garde(range(min = 1))]
    pub objects_per_delete_call: u32,
    /// Restore checkpoint object authorization page size.
    #[garde(range(min = 1))]
    pub restore_page_size: usize,
    /// Maximum plaintext conversation history bytes across checkpoints.
    #[garde(range(min = 1))]
    pub max_history_bytes: i64,
}

impl Default for DurableTaskCheckpointTuning {
    fn default() -> Self {
        let times = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            keep_generations: times.keep_generations,
            upload_link_ttl_minutes: whole(times.upload_link_ttl, MINUTE),
            download_link_ttl_minutes: whole(times.download_link_ttl, MINUTE),
            transfer_window_minutes: whole(times.transfer_window, MINUTE),
            restore_pin_minutes: whole(times.restore_pin, MINUTE),
            orphan_after_minutes: whole(times.orphan_after, MINUTE),
            objects_per_delete_call: times.delete_batch_size,
            restore_page_size: times.restore_page_size,
            max_history_bytes: times.max_history_bytes,
        }
    }
}

/// `[fleet.create]`: a fleet create from its first message.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct FleetCreateTuning {
    /// A repeated create within this returns the first answer.
    #[garde(range(min = 1))]
    pub replay_window_hours: u32,
}

impl Default for FleetCreateTuning {
    fn default() -> Self {
        let create = afd_fleet_lifecycle::tuning::FleetTuning::default();
        Self {
            replay_window_hours: whole(create.replay_window, HOUR),
        }
    }
}
