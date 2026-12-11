//! Optional platform-owned R2 location; credentials stay in the existing vault.

use super::{Fault, PLATFORM_ADMIN_WORKSPACE_KNOB};
use af_core::env::{EnvSource, optional};
use af_core::id::Uuid7;
use afd_fleet::durable_task::storage::CheckpointStorageConfig;

/// JSON location and existing platform vault reference; contains no secret bytes.
pub const CHECKPOINT_STORAGE_KNOB: &str = "R2_CHECKPOINT_STORAGE";

pub(super) fn read<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
    admin: Option<&Uuid7>,
) -> Option<garde::Valid<CheckpointStorageConfig>> {
    let raw = optional(env, CHECKPOINT_STORAGE_KNOB)?;
    let parsed = serde_json::from_str::<CheckpointStorageConfig>(&raw)
        .ok()
        .and_then(|config| garde::Unvalidated::new(config).validate().ok());
    if parsed.is_none() {
        faults.push(Fault::Invalid {
            knob: CHECKPOINT_STORAGE_KNOB,
            why: "requires a private R2 account or Tigris HTTPS endpoint, bucket and existing credential_name"
                .to_owned(),
        });
        return None;
    }
    if admin.is_none() {
        tracing::warn!(
            event = "checkpoint_storage_degraded_without_admin_workspace",
            knob = PLATFORM_ADMIN_WORKSPACE_KNOB,
            "checkpoint storage is configured without PLATFORM_ADMIN_WORKSPACE_ID; \
             degrading cleanly until platform admin workspace is primed"
        );
        return None;
    }
    parsed
}
