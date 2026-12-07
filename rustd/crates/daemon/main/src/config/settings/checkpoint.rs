//! `[checkpoint]`: the cipher, the storage, maintenance and save ceilings.

use garde::Validate;
use serde::Deserialize;

use super::seconds;

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Checkpoint {
    /// `aes_256_gcm` or `plain`; unset, new checkpoints are encrypted.
    #[garde(skip)]
    pub cipher: Option<af_wire::durable_task::CheckpointCipher>,
    #[garde(dive)]
    pub storage: CheckpointStorage,
    #[garde(dive)]
    pub maintenance: CheckpointMaintenance,
    /// Maximum expanded tree entries checked during manifest verification.
    #[garde(range(min = 1))]
    pub max_tree_entries: usize,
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
        let tasks = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            cipher: None,
            storage: CheckpointStorage::default(),
            maintenance: CheckpointMaintenance::default(),
            max_tree_entries: tasks.max_tree_entries,
            turn_save_ceiling_bytes: ceilings.turn,
            task_base_save_ceiling_bytes: ceilings.task_base,
            task_increment_save_ceiling_bytes: ceilings.task_increment,
        }
    }
}

/// `[checkpoint.storage]`: optional R2 location plus transfer client bounds.
#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct CheckpointStorage {
    #[garde(skip)]
    pub endpoint: Option<String>,
    #[garde(skip)]
    pub bucket: Option<String>,
    #[garde(skip)]
    pub credential_name: Option<String>,
    /// Concurrent presigned URL signing operations for task and turn checkpoints.
    #[garde(range(min = 1))]
    pub signing_concurrency: usize,
    /// Per-request `object_store` R2 retry timeout, in seconds.
    #[garde(range(min = 1))]
    pub request_timeout_seconds: u32,
    /// End-to-end guarded HTTP client timeout for storage and GitHub calls.
    #[garde(range(min = 1))]
    pub http_client_timeout_seconds: u32,
}

impl Default for CheckpointStorage {
    fn default() -> Self {
        let tasks = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            endpoint: None,
            bucket: None,
            credential_name: None,
            signing_concurrency: tasks.signing_concurrency,
            request_timeout_seconds: seconds(
                afd_fleet::durable_task::storage::DEFAULT_REQUEST_TIMEOUT,
            ),
            http_client_timeout_seconds: seconds(crate::serve::STORAGE_CLIENT_TIMEOUT),
        }
    }
}

impl CheckpointStorage {
    /// Returns the validated R2 identity when any of its three fields is set.
    pub(in crate::config) fn location(
        &self,
    ) -> Result<Option<afd_fleet::durable_task::storage::CheckpointStorageConfig>, String> {
        match (&self.endpoint, &self.bucket, &self.credential_name) {
            (None, None, None) => Ok(None),
            (Some(endpoint), Some(bucket), Some(credential_name)) => {
                let config = afd_fleet::durable_task::storage::CheckpointStorageConfig {
                    endpoint: endpoint.clone(),
                    bucket: bucket.clone(),
                    credential_name: credential_name.clone(),
                };
                garde::Unvalidated::new(config)
                    .validate()
                    .map(|valid| Some(valid.into_inner()))
                    .map_err(|report| format!("checkpoint.storage: {report}"))
            }
            _ => Err(
                "checkpoint.storage: endpoint, bucket, and credential_name must all be set together"
                    .to_owned(),
            ),
        }
    }
}

/// `[checkpoint.maintenance]`: checkpoint GC cadence and R2 delete parallelism.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct CheckpointMaintenance {
    /// Period between checkpoint maintenance passes and purge claim lease.
    #[garde(range(min = 1))]
    pub period_seconds: u32,
    /// Concurrent R2 delete calls per checkpoint purge pass.
    #[garde(range(min = 1))]
    pub purge_concurrency: usize,
}

impl Default for CheckpointMaintenance {
    fn default() -> Self {
        let tasks = afd_fleet::durable_task::policy::DurableTaskTimes::default();
        Self {
            period_seconds: seconds(tasks.maintenance_period),
            purge_concurrency: tasks.purge_concurrency,
        }
    }
}
