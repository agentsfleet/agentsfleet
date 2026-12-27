//! The run plane's deployment settings: retries, scan sizes, cache sizes and
//! turn checkpoint lifetimes.
//!
//! Each default is the number the plane ran with before it was a setting.

use std::time::Duration;

/// The deployment's run-plane settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunLimits {
    /// Runs one turn is issued before it fails.
    pub max_runs_per_turn: u32,
    /// Waiting turns one assignment pass considers.
    pub assign_batch_size: usize,
    /// Model price books the replica holds.
    pub price_book_cache_count: u64,
    /// Turn checkpoint lifetimes.
    pub turn_checkpoints: TurnCheckpointLimits,
    /// Durable tasks' slices, operations and checkpoints.
    pub tasks: crate::durable_task::policy::DurableTaskTimes,
    /// The most new content one save uploads, by kind of save.
    pub save_ceilings: super::save_ceilings::SaveCeilings,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            max_runs_per_turn: af_core::limits::DEFAULT_MAX_RUNS_PER_TURN,
            assign_batch_size: super::assign::MAX_CANDIDATES_PER_POLL,
            price_book_cache_count: super::cache::PRICE_BOOK_CAPACITY,
            turn_checkpoints: TurnCheckpointLimits::default(),
            tasks: crate::durable_task::policy::DurableTaskTimes::default(),
            save_ceilings: super::save_ceilings::SaveCeilings::default(),
        }
    }
}

impl RunLimits {
    /// The retry ceiling as the `earlier_runs` count statements return.
    pub(crate) fn runs_per_turn(&self) -> i64 {
        i64::from(self.max_runs_per_turn)
    }
}

/// How long a turn checkpoint and its transfers live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnCheckpointLimits {
    /// A settled turn's checkpoint is deleted after this.
    pub retention: Duration,
    /// How long a checkpoint's uploads or restore may run in total.
    pub transfer_window: Duration,
    /// A checkpoint being restored cannot be deleted during this window.
    pub restore_pin: Duration,
    /// An upload never committed is deletable after this.
    pub orphan_after: Duration,
}

impl Default for TurnCheckpointLimits {
    fn default() -> Self {
        Self {
            retention: super::turn_checkpoint::RETENTION,
            transfer_window: super::turn_checkpoint::TRANSFER,
            restore_pin: super::turn_checkpoint::PIN,
            orphan_after: super::turn_checkpoint::ORPHAN,
        }
    }
}

impl TurnCheckpointLimits {
    pub(crate) fn retention_seconds(&self) -> i32 {
        seconds(self.retention)
    }

    pub(crate) fn transfer_seconds(&self) -> i32 {
        seconds(self.transfer_window)
    }

    pub(crate) fn pin_seconds(&self) -> i32 {
        seconds(self.restore_pin)
    }

    pub(crate) fn orphan_seconds(&self) -> i32 {
        seconds(self.orphan_after)
    }
}

/// Whole seconds as the `int` interval statements bind, saturating.
pub(crate) fn seconds(duration: Duration) -> i32 {
    i32::try_from(duration.as_secs()).unwrap_or(i32::MAX)
}
