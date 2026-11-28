//! Supervisor-only checkpoint protocol; keys and signed URLs never enter chat.

mod manifest;
mod objects;
mod plan;

pub use manifest::{
    CheckpointBlock, CheckpointEntry, CheckpointFile, CheckpointPage, CheckpointPageInput,
    one_layout, sized_blocks,
};
pub use objects::{
    CheckpointAuthorizationInput, CheckpointAuthorizations, CheckpointCipher,
    CheckpointKeyRotation, CheckpointObject, CheckpointObjectStatus, CheckpointObjectsInput,
    CheckpointObjectsPage, CheckpointPlaintext, CheckpointTransfer, CheckpointUpload,
    CheckpointUploadsInput,
};
pub use plan::{
    CheckpointCommitInput, CheckpointLink, CheckpointMode, CheckpointPin, CheckpointPinInput,
    CheckpointPlan, CheckpointPlanInput, CheckpointReadQuery, CheckpointSandbox,
    CheckpointTransferPurpose,
};

/// Current independently validated capture/restore format: a manifest's pages
/// list a workspace's files, or the chunks of its volume.
pub const CHECKPOINT_FORMAT: u32 = 2;
/// Largest plaintext chunk retained in one authenticated buffer.
pub const CHECKPOINT_OBJECT_BYTES: u64 = 8 * 1024 * 1024;
/// The bytes one chunk of a workspace's volume holds unless its runner's
/// file says otherwise, and the most any holds: 8 MiB.
///
/// It is the size of a file's chunk (Indy, Nov 28, 2026: "8 MiB (today's
/// file chunk)"), and the object bound itself: a chunk is stored as one
/// object, and no object holds more.
pub const CHECKPOINT_BLOCK_BYTES: u64 = CHECKPOINT_OBJECT_BYTES;
/// The fewest bytes a chunk of a volume holds: one sector, the unit a block
/// device's requests are addressed in.
pub const CHECKPOINT_BLOCK_BYTES_MIN: u64 = 512;

/// Whether a volume may be cut into chunks of `bytes`: a power of two, so
/// every chunk starts on a sector, from one sector to one object.
#[must_use]
pub const fn block_bytes_allowed(bytes: u64) -> bool {
    bytes.is_power_of_two()
        && bytes >= CHECKPOINT_BLOCK_BYTES_MIN
        && bytes <= CHECKPOINT_BLOCK_BYTES
}
/// Maximum bytes in a complete serialized page.
pub const CHECKPOINT_PAGE_BYTES: usize = 1024 * 1024;
/// Maximum objects registered or authorized in one request.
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
