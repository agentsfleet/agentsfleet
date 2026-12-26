//! Durable tasks, their checkpoints and the fleet create replay window.

use garde::Validate;
use serde::Deserialize;

use super::{DAY, HOUR, MINUTE, SECOND, whole};

/// Durable tasks.
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DurableTasksTuning {
    /// How long a task works in one run before its goal is checked; its funds
    /// are checked before each.
    #[garde(range(min = 1))]
    pub slice_seconds: u32,
    /// How long one task operation may take.
    #[garde(range(min = 1))]
    pub operation_timeout_seconds: u32,
    /// A finished task's records are kept this long.
    #[garde(range(min = 1))]
    pub terminal_retention_days: u32,
    /// Task checkpoints stored in R2.
    #[garde(dive)]
    pub checkpoints: DurableTaskCheckpointTuning,
}

impl Default for DurableTasksTuning {
    fn default() -> Self {
        let times = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            slice_seconds: whole(times.slice, SECOND),
            operation_timeout_seconds: whole(times.operation_timeout, SECOND),
            terminal_retention_days: whole(times.terminal_retention, DAY),
            checkpoints: DurableTaskCheckpointTuning::default(),
        }
    }
}

/// Task checkpoints stored in object storage.
#[derive(Debug, Clone, Deserialize, Validate)]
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
    /// Best-effort build-cache tier ceilings and directory configuration.
    #[garde(dive)]
    pub build_cache: af_wire::durable_task::BuildCacheSettings,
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
            build_cache: af_wire::durable_task::BuildCacheSettings::default(),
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
