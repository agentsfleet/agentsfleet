//! Fleet-scoped file uploads backed by Postgres (`fleet.uploads`) and the
//! private Cloudflare R2 bucket configured under `[checkpoint.storage]`.
//!
//! Files are stored directly over TLS under R2 server-side encryption (SSE-S3)
//! with plaintext SHA-256 verification on download; no per-workspace upload
//! secret is stored in `vault.secrets`.

mod artifact;
pub use artifact::ArtifactReader;
mod sniff;
mod store;

use std::sync::Arc;

use af_core::error_code::{self, ErrorCode};
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;

use crate::durable_task::storage::R2CheckpointStore;
use crate::error::detail::{
    DETAIL_UPLOAD_CREATE_CONFLICT, DETAIL_UPLOAD_FLEET_NOT_FOUND, DETAIL_UPLOAD_MESSAGE_CONFLICT,
    DETAIL_UPLOAD_STORAGE_UNAVAILABLE, DETAIL_UPLOAD_TOO_LARGE,
};
use crate::error::{Error, ErrorKind};

pub use self::sniff::detect_media_type;

/// Per-file byte ceiling for uploaded conversation files (20 MiB).
// limit: FS01
pub const MAX_UPLOAD_BYTES: u64 = 20 * 1024 * 1024;

/// Which endpoint owns a retried upload's `operation_id`, deciding its `409` code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadConflictKind {
    /// `POST .../fleets/{fleet_id}/messages` (`UZ-AGT-016`).
    Message,
    /// `POST .../fleets` (`UZ-FLEET-004`).
    Create,
}

/// Refusals raised by the upload store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UploadRefusal {
    /// Upload storage is unconfigured or the bucket rejected the write (`503 UZ-AGT-028`).
    #[error("upload storage unavailable")]
    StorageUnavailable,
    /// Uploaded file exceeds `MAX_UPLOAD_BYTES` (`413 UZ-REQ-002`).
    #[error("uploaded file exceeds the 20 MiB limit")]
    TooLarge,
    /// Retried message `operation_id` differs in bytes or name (`409 UZ-AGT-016`).
    #[error("message upload replay conflict")]
    MessageReplayConflict,
    /// Retried fleet-create `operation_id` differs in bytes or name (`409 UZ-FLEET-004`).
    #[error("fleet create upload replay conflict")]
    CreateReplayConflict,
    /// Owning fleet is absent or deleted (`404 UZ-AGT-009`).
    #[error("upload target fleet not found")]
    FleetNotFound,
}

impl UploadRefusal {
    /// The registry error code this refusal maps to.
    #[must_use]
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::StorageUnavailable => error_code::UPLOAD_STORAGE_UNAVAILABLE,
            Self::TooLarge => error_code::PAYLOAD_TOO_LARGE,
            Self::MessageReplayConflict => error_code::AGENTSFLEET_OPERATION_CONFLICT,
            Self::CreateReplayConflict => error_code::FLEET_REPLAY,
            Self::FleetNotFound => error_code::AGENTSFLEET_NOT_FOUND,
        }
    }

    /// The safe client-visible sentence for this refusal.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::StorageUnavailable => DETAIL_UPLOAD_STORAGE_UNAVAILABLE,
            Self::TooLarge => DETAIL_UPLOAD_TOO_LARGE,
            Self::MessageReplayConflict => DETAIL_UPLOAD_MESSAGE_CONFLICT,
            Self::CreateReplayConflict => DETAIL_UPLOAD_CREATE_CONFLICT,
            Self::FleetNotFound => DETAIL_UPLOAD_FLEET_NOT_FOUND,
        }
    }
}

/// One incoming multipart file part handed to [`Uploads::store_part`].
#[derive(Debug, Clone)]
pub struct StoreUploadInput {
    /// Owning workspace identifier.
    pub workspace_id: Uuid7,
    /// Owning fleet identifier.
    pub fleet_id: Uuid7,
    /// Caller-supplied `UUIDv7` request operation identifier.
    pub operation_id: Uuid7,
    /// Zero-based position of this `file` part within the multipart request.
    pub part_index: usize,
    /// Endpoint conflict code family when a replay digest mismatches.
    pub conflict_kind: UploadConflictKind,
    /// Verbatim filename as sent by the caller; `None` when unnamed.
    pub name: Option<String>,
    /// Caller-declared MIME type (never trusted over magic-byte sniffing).
    pub declared_media_type: Option<String>,
    /// Raw uploaded file bytes (at most `MAX_UPLOAD_BYTES`).
    pub bytes: Vec<u8>,
}

/// Metadata for a durable stored upload, returned by [`Uploads::store_part`] and [`Uploads::list_by_ids`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredUpload {
    /// Minted `UUIDv7` upload identifier.
    pub id: Uuid7,
    /// Verbatim filename as sent (`None` when unnamed).
    pub name: Option<String>,
    /// Magic-byte-proven media type.
    pub media_type: String,
    /// Exact byte length of the stored file.
    pub size_bytes: u64,
    /// Lowercase hex SHA-256 digest of the stored bytes.
    pub sha256: String,
}

/// Durable upload store sharing the deployment's `[checkpoint.storage]` bucket.
#[derive(Clone, Debug)]
pub struct Uploads {
    database: Db,
    storage: Option<Arc<R2CheckpointStore>>,
    entropy: Entropy,
    bus: Option<afd_bus::Handle>,
}

impl Uploads {
    /// Builds an upload store over `database` and optional `[checkpoint.storage]` bucket.
    #[must_use]
    pub const fn new(
        database: Db,
        storage: Option<Arc<R2CheckpointStore>>,
        entropy: Entropy,
    ) -> Self {
        Self {
            database,
            storage,
            entropy,
            bus: None,
        }
    }

    /// Attaches the daemon bus so orphan purge records wake checkpoint maintenance.
    #[must_use]
    pub fn with_bus(mut self, bus: afd_bus::Handle) -> Self {
        self.bus = Some(bus);
        self
    }

    /// Emits `upload_refused` when bucket storage is unavailable before part buffering.
    pub fn log_storage_unavailable(&self, workspace_id: &Uuid7, fleet_id: Option<&Uuid7>) {
        let event = EVENT_REFUSED;
        let workspace_id = workspace_id.as_str();
        let fleet_id = fleet_id.map(Uuid7::as_str);
        let error_code = UploadRefusal::StorageUnavailable.code().as_str();
        tracing::warn!(event, workspace_id, fleet_id, error_code); // log-id-allowed: operator upload audit event (no file name or bytes)
    }

    /// Whether bucket storage is configured for uploads.
    #[must_use]
    pub const fn is_configured(&self) -> bool {
        self.storage.is_some()
    }

    /// Signs a fleet-scoped GET download URL for one stored upload, or returns
    /// `Ok(None)` when bucket storage is not configured.
    ///
    /// # Errors
    /// Returns a storage error if signing fails.
    pub async fn sign_download(
        &self,
        workspace_id: &Uuid7,
        upload_id: &Uuid7,
        lifetime: std::time::Duration,
    ) -> crate::Result<Option<String>> {
        let Some(store) = self.storage.as_ref() else {
            return Ok(None);
        };
        store
            .sign_upload_download(workspace_id, upload_id, lifetime)
            .await
            .map(Some)
    }

    /// Constructs a refusal error carrying an optional underlying cause.
    pub(crate) fn refused(
        reason: UploadRefusal,
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Error {
        Error::from(ErrorKind::UploadRefused { reason, source })
    }
}

pub(super) const EVENT_STORED: &str = "upload_stored";
const EVENT_REFUSED: &str = "upload_refused";

#[derive(sqlx::FromRow)]
pub(super) struct UploadRow {
    pub(super) id: Uuid7,
    pub(super) name: Option<String>,
    pub(super) media_type: String,
    pub(super) size_bytes: i64,
    pub(super) sha256: String,
    pub(super) bucket_reference: String,
    pub(super) stored_at: Option<jiff_sqlx::Timestamp>,
}

pub(super) fn row_to_stored(row: UploadRow) -> crate::Result<StoredUpload> {
    let size_bytes = u64::try_from(row.size_bytes)
        .map_err(|_negative| Error::from(ErrorKind::SequenceCorrupt))?;
    Ok(StoredUpload {
        id: row.id,
        name: row.name,
        media_type: row.media_type,
        size_bytes,
        sha256: row.sha256,
    })
}

pub(super) fn upload_receipt_scope(
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    part_index: usize,
) -> String {
    format!("{workspace_id}:fleet:{fleet_id}:upload:{part_index}")
}

pub(super) fn upload_request_digest(sha256: &str, name: Option<&str>) -> String {
    let mut preimage = Vec::with_capacity(sha256.len() + name.map_or(0, str::len) + 16);
    preimage.extend_from_slice(sha256.as_bytes());
    preimage.push(0);
    match name {
        Some(raw) => {
            preimage.push(1);
            preimage.extend_from_slice(raw.as_bytes());
        }
        None => preimage.push(0),
    }
    af_core::etag::sha256_hex(&preimage)
}

pub(super) fn log_refused(
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    upload_id: Option<&Uuid7>,
    reason: UploadRefusal,
) {
    let event = EVENT_REFUSED;
    let workspace_id = workspace_id.as_str();
    let fleet_id = fleet_id.as_str();
    let upload_id = upload_id.map(Uuid7::as_str);
    let error_code = reason.code().as_str();
    tracing::warn!(event, workspace_id, fleet_id, upload_id, error_code); // log-id-allowed: operator upload audit event (no file name or bytes)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test constructs deterministic Uuid7")]
    use super::{UploadRefusal, UploadRow, Uploads, row_to_stored, upload_request_digest};
    use af_crypto::entropy::Entropy;

    #[tokio::test]
    async fn refusal_sentences_unconfigured_signing_and_unnamed_digest_behave_cleanly() {
        for refusal in [
            UploadRefusal::StorageUnavailable,
            UploadRefusal::TooLarge,
            UploadRefusal::MessageReplayConflict,
            UploadRefusal::CreateReplayConflict,
            UploadRefusal::FleetNotFound,
        ] {
            assert_ne!(refusal.code().as_str(), "");
            assert_ne!(refusal.detail(), "");
        }
        assert_ne!(
            upload_request_digest("abc", None),
            upload_request_digest("abc", Some("a.txt"))
        );
        let uploads = Uploads::new(afd_db::test_util::unreachable_db(), None, Entropy::new());
        let id = af_core::id::Uuid7::parse("019f0000-0000-7000-8000-000000000001").expect("uuid");
        let link = uploads
            .sign_download(&id, &id, std::time::Duration::from_secs(60))
            .await
            .unwrap_or(Some(String::new()));
        assert!(link.is_none());
        let bad = UploadRow {
            id,
            name: None,
            media_type: "text/plain".to_owned(),
            size_bytes: -1,
            sha256: "a".repeat(64),
            bucket_reference: "b".to_owned(),
            stored_at: None,
        };
        let err = row_to_stored(bad).expect_err("negative size must fail");
        assert_eq!(err.code(), af_core::error_code::INTERNAL_DB_QUERY);
    }
}
