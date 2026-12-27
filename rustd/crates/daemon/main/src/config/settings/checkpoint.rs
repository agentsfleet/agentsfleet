//! `[checkpoint]`: object storage for workspace and durable-task checkpoints.

use garde::Validate;
use serde::Deserialize;

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Checkpoint {
    #[garde(dive)]
    pub storage: Option<afd_fleet::durable_task::storage::CheckpointStorageConfig>,
}
