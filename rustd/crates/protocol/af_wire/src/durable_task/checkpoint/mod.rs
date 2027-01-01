//! Supervisor-only checkpoint protocol; keys and signed URLs never enter chat.

mod build_cache;
mod files;
mod manifest;
mod objects;
mod plan;

pub use build_cache::{
    BuildCacheCaps, BuildCacheSettings, DEFAULT_BUILD_CACHE_DIRECTORIES,
    DEFAULT_BUILD_CACHE_MAX_BYTES, DEFAULT_BUILD_CACHE_MAX_ENTRIES,
};
pub use files::{
    DurableTaskFileDownloadQuery, DurableTaskFileEntry, DurableTaskFilesResponse,
    RunnerDurableTaskFileDownloadQuery, RunnerDurableTaskFilesQuery,
};
pub use manifest::{
    CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointPage, CheckpointPageInput,
    CheckpointTier,
};
pub use objects::{
    CheckpointAuthorizationInput, CheckpointAuthorizations, CheckpointCipher,
    CheckpointKeyRotation, CheckpointObject, CheckpointObjectStatus, CheckpointObjectsInput,
    CheckpointObjectsPage, CheckpointPlaintext, CheckpointTransfer, CheckpointUpload,
    CheckpointUploadsInput,
};
pub use plan::{
    CheckpointCommitInput, CheckpointLink, CheckpointMode, CheckpointPin, CheckpointPinInput,
    CheckpointPinReleaseQuery, CheckpointPlan, CheckpointPlanInput, CheckpointReadQuery,
    CheckpointSandbox, CheckpointTransferPurpose,
};

/// Object kind for required workspace file chunks and bundles.
pub const CHECKPOINT_FILE_KIND: &str = "file";
/// Object kind for best-effort build-cache file chunks and bundles.
pub const CHECKPOINT_BUILD_CACHE_KIND: &str = "build_cache";

/// Current independently validated capture/restore format.
pub const CHECKPOINT_FORMAT: u32 = 2;
/// Largest plaintext chunk retained in one authenticated buffer.
// limit: FS07
pub const CHECKPOINT_OBJECT_BYTES: u64 = 8 * 1024 * 1024;
/// The most one stored object takes.
///
/// A full chunk that did not compress, the 16-byte tag AES-256-GCM adds and
/// the byte naming its stored form: `af_chunk_store::MAX_OBJECT_BYTES`,
/// which asserts the sum.
pub const CHECKPOINT_STORED_OBJECT_BYTES: u64 = CHECKPOINT_OBJECT_BYTES + 16 + 1;
/// Maximum bytes in a complete serialized page.
// limit: FS07
pub const CHECKPOINT_PAGE_BYTES: usize = 1024 * 1024;
/// Maximum objects registered or authorized in one request.
// limit: FS07
pub const CHECKPOINT_BATCH: usize = 256;

pub(super) fn digest<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Ok(())
    } else {
        Err(garde::Error::new("expected lowercase SHA-256"))
    }
}
