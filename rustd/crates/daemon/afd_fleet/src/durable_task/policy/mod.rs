//! Durable task timing and checkpoint retention defaults.

use af_wire::durable_task::{BuildCacheCaps, DECISION_TIME, HANDOFF_TIME};
use std::time::Duration;

/// How long a durable task's slices, operations and checkpoints live, and how
/// many checkpoints it keeps.
///
/// Each default is the number the task plane ran with before it was a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DurableTaskTimes {
    /// How long a task works in one run before its goal is checked; its funds
    /// are checked before each. The run is given more time for that check and
    /// for its hand-off ([`Self::run_seconds`]).
    pub slice: Duration,
    /// How long one task operation may take.
    pub operation_timeout: Duration,
    /// A finished task's records are kept this long.
    pub terminal_retention: Duration,
    /// Newest checkpoints kept per task.
    pub keep_generations: u32,
    /// How long a runner's presigned upload link stays valid.
    pub upload_link_ttl: Duration,
    /// How long a runner's presigned download link stays valid.
    pub download_link_ttl: Duration,
    /// How long a checkpoint's uploads or restore may run in total.
    pub transfer_window: Duration,
    /// A checkpoint being restored cannot be deleted during this window.
    pub restore_pin: Duration,
    /// An upload never committed is deletable after this.
    pub orphan_after: Duration,
    /// Objects deleted per storage call.
    pub delete_batch_size: u32,
    /// Best-effort build-cache byte and entry ceilings, enforced independently of required state.
    pub build_cache: BuildCacheCaps,
}

impl Default for DurableTaskTimes {
    fn default() -> Self {
        Self {
            slice: super::run::SLICE,
            operation_timeout: super::decision::OPERATION_TIMEOUT,
            terminal_retention: super::checkpoint::TERMINAL,
            keep_generations: super::checkpoint::LIVE_GENERATIONS,
            upload_link_ttl: super::checkpoint::LINK,
            download_link_ttl: super::checkpoint::LINK,
            transfer_window: super::checkpoint::TRANSFER,
            restore_pin: super::checkpoint::PIN,
            orphan_after: super::checkpoint::ORPHAN,
            delete_batch_size: super::checkpoint::GC_BATCH,
            build_cache: BuildCacheCaps::DEFAULT,
        }
    }
}

impl DurableTaskTimes {
    /// How long one task run may take: its slice of work, then the time kept
    /// for the goal check it ends on and for its hand-off.
    pub(crate) fn run_seconds(&self) -> i32 {
        let kept = DECISION_TIME.saturating_add(HANDOFF_TIME);
        crate::run::limits::seconds(self.slice.saturating_add(kept))
    }

    pub(crate) fn terminal_seconds(&self) -> i32 {
        crate::run::limits::seconds(self.terminal_retention)
    }

    pub(crate) fn transfer_seconds(&self) -> i32 {
        crate::run::limits::seconds(self.transfer_window)
    }

    pub(crate) fn pin_seconds(&self) -> i32 {
        crate::run::limits::seconds(self.restore_pin)
    }

    pub(crate) fn orphan_seconds(&self) -> i32 {
        crate::run::limits::seconds(self.orphan_after)
    }

    pub(crate) fn live_generations(&self) -> i64 {
        i64::from(self.keep_generations)
    }

    pub(crate) fn gc_batch(&self) -> i64 {
        i64::from(self.delete_batch_size)
    }
}
