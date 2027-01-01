//! Private immutable custody on Cloudflare R2 or Tigris; the task lifecycle owns every authorization.

mod backend;
mod multipart;
pub(crate) use multipart::Object;
mod bounded;
mod keys;
mod read;
pub(crate) mod registration;
mod signing;
mod transfer;

pub use keys::{CheckpointKeys, RetiredCheckpoints, chunk_cipher};
pub(crate) use keys::{Held, WorkspaceKey, recorded};
pub(crate) use read::read_checkpoint_object_from;
pub(crate) use transfer::{DELETE_OBJECTS_KEYS, StorageSession};

use af_core::id::Uuid7;
use garde::Validate;
use std::sync::Arc;

/// Platform-owned location and Secret reference, never selected by a fleet.
#[derive(Debug, Clone, Validate, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointStorageConfig {
    /// The S3 endpoint as an HTTPS origin; a Cloudflare R2 account endpoint,
    /// Tigris, or any S3 service. The operator names it, never a fleet, and
    /// `verify_bucket` proves create-only writes and bound checksums before
    /// the first checkpoint, so the shape is all this checks.
    #[garde(custom(af_validate::https_origin))]
    pub endpoint: String,
    /// Deployment's private bucket.
    // not a limit: S3 bucket naming format (3-63 chars), documented under [checkpoint.storage]
    #[garde(
        length(bytes, min = 3, max = 63),
        pattern(r"^[a-z0-9][a-z0-9.-]+[a-z0-9]$")
    )]
    pub bucket: String,
    /// Existing platform-admin vault row holding scoped R2 access credentials.
    // not a limit: vault secret names are already capped at 64 bytes (DM12); 255 only guards config parsing
    #[garde(length(bytes, min = 1, max = 255), custom(af_validate::nul_free))]
    pub credential_name: String,
}

/// Existing SDK transport and the workspaces' checkpoint keys, shared across task operations.
#[derive(Clone)]
pub struct R2CheckpointStore {
    config: garde::Valid<CheckpointStorageConfig>,
    bucket_reference: String,
    admin_workspace: Uuid7,
    keys: CheckpointKeys,
    client: reqwest::Client,
    verified: Arc<tokio::sync::OnceCell<()>>,
}

impl std::fmt::Debug for R2CheckpointStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("R2CheckpointStore(private)")
    }
}

impl R2CheckpointStore {
    pub(crate) fn bucket_reference(&self) -> &str {
        &self.bucket_reference
    }

    /// One vault read and SDK client per bounded transfer batch.
    pub(crate) async fn session(&self) -> crate::Result<StorageSession<'_>> {
        Ok(StorageSession {
            store: self,
            backend: self.backend().await?,
        })
    }

    /// The deployment's cipher and every workspace's checkpoint key.
    pub(crate) const fn keys(&self) -> &CheckpointKeys {
        &self.keys
    }

    /// Uses the workspaces' checkpoint keys, admin Secret custody and guarded HTTPS client.
    #[must_use]
    pub fn new(
        config: garde::Valid<CheckpointStorageConfig>,
        admin_workspace: Uuid7,
        keys: CheckpointKeys,
        client: reqwest::Client,
    ) -> Self {
        let bucket_reference = af_core::etag::sha256_hex(
            format!(
                "{}/{}",
                config.endpoint.trim_end_matches('/'),
                config.bucket
            )
            .as_bytes(),
        );
        Self {
            config,
            bucket_reference,
            admin_workspace,
            keys,
            client,
            verified: Arc::new(tokio::sync::OnceCell::new()),
        }
    }
}
