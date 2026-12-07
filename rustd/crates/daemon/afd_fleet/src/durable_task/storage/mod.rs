//! Private immutable R2 custody; the task lifecycle owns every authorization.

mod backend;
mod bounded;
mod keys;
pub(crate) mod registration;
mod signing;
mod transfer;

pub use keys::{CheckpointKeys, RetiredCheckpoints, chunk_cipher};
pub(crate) use keys::{Held, WorkspaceKey, recorded};
pub(crate) use transfer::StorageSession;

use af_core::id::Uuid7;
use garde::Validate;
use std::sync::Arc;

/// Platform-owned location and Secret reference, never selected by a fleet.
#[derive(Debug, Clone, Validate, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointStorageConfig {
    /// Exact account endpoint; public bucket URLs and arbitrary hosts are refused.
    #[garde(
        length(bytes, max = 160),
        pattern(r"^https://[a-f0-9]{32}(\.(eu|fedramp))?\.r2\.cloudflarestorage\.com/?$")
    )]
    pub endpoint: String,
    /// Deployment's private bucket.
    #[garde(
        length(bytes, min = 3, max = 63),
        pattern(r"^[a-z0-9][a-z0-9.-]+[a-z0-9]$")
    )]
    pub bucket: String,
    /// Existing platform-admin vault row holding scoped R2 access credentials.
    #[garde(length(bytes, min = 1, max = 255), custom(af_validate::nul_free))]
    pub credential_name: String,
}

/// Default per-request retry timeout for R2 `object_store` operations.
pub const DEFAULT_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Existing SDK transport and the workspaces' checkpoint keys, shared across task operations.
#[derive(Clone)]
pub struct R2CheckpointStore {
    config: garde::Valid<CheckpointStorageConfig>,
    bucket_reference: String,
    admin_workspace: Uuid7,
    keys: CheckpointKeys,
    client: reqwest::Client,
    request_timeout: std::time::Duration,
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
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            verified: Arc::new(tokio::sync::OnceCell::new()),
        }
    }

    /// Replaces the per-request R2 operation timeout.
    #[must_use]
    pub const fn with_request_timeout(mut self, request_timeout: std::time::Duration) -> Self {
        self.request_timeout = request_timeout;
        self
    }
}
