//! `[checkpoint]`: the cipher, the storage and the save ceilings.

use garde::Validate;
use serde::Deserialize;

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Checkpoint {
    /// `aes_256_gcm` or `plain`; unset, new checkpoints are encrypted.
    #[garde(skip)]
    pub cipher: Option<af_wire::durable_task::CheckpointCipher>,
    #[garde(dive)]
    pub storage: Option<afd_fleet::durable_task::storage::CheckpointStorageConfig>,
    /// The most new bytes one turn save uploads; a save above it is refused.
    /// Indy's number (Nov 28, 2026).
    /// Bounded by the Postgres `BIGINT` that records a plan's upload budget.
    #[garde(range(min = 1, max = i64::MAX.unsigned_abs()))]
    pub turn_save_ceiling_bytes: u64,
    /// The most new bytes a task's base uploads. Indy's number (Nov 28, 2026).
    #[garde(range(min = 1, max = i64::MAX.unsigned_abs()))]
    pub task_base_save_ceiling_bytes: u64,
    /// The most new bytes one task increment uploads. Indy's number
    /// (Nov 28, 2026).
    #[garde(range(min = 1, max = i64::MAX.unsigned_abs()))]
    pub task_increment_save_ceiling_bytes: u64,
}

impl Default for Checkpoint {
    fn default() -> Self {
        let ceilings = afd_fleet::run::save_ceilings::SaveCeilings::default();
        Self {
            cipher: None,
            storage: None,
            turn_save_ceiling_bytes: ceilings.turn,
            task_base_save_ceiling_bytes: ceilings.task_base,
            task_increment_save_ceiling_bytes: ceilings.task_increment,
        }
    }
}
