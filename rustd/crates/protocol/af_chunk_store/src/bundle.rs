//! Small files packed side by side into shared bundle objects.
//!
//! ```text
//!   0 < size < PACKED_BELOW   ─► appended to the open bundle at (offset, length)
//!   the next file would pass BUNDLE_BYTES ─► the open bundle is finished first
//!   size 0 or ≥ PACKED_BELOW  ─► not packed: no object, or chunks of its own
//! ```
//!
//! A save reads its quiesce twice: once to register what it stores, once to
//! upload it. Fed the same files in the same order, a packer finishes the
//! same bundles byte for byte, so the second read rebuilds exactly what the
//! first registered. Files arrive in path order, so a bundle holds a run of
//! neighbouring paths and a restore reads each bundle once for that run.
//!
//! Both sizes are the ones Indy approved for `M266_003` §2 (Dec 09, 2026).

use zeroize::Zeroizing;

use crate::{Result, error::refused};

/// The most plaintext one bundle holds: a file that would take it past this
/// starts the next bundle.
pub const BUNDLE_BYTES: u64 = 4 * 1024 * 1024;

/// A file smaller than this, and not empty, is packed; a larger one keeps
/// chunks of its own.
pub const PACKED_BELOW: u64 = 1024 * 1024;

/// Whether a file of `size` bytes is packed into a bundle.
#[must_use]
pub const fn packs(size: u64) -> bool {
    size > 0 && size < PACKED_BELOW
}

/// One file's place in a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// The file's path, relative to the workspace.
    pub path: String,
    /// Where its bytes start in the bundle.
    pub offset: u32,
    /// How many bytes it is.
    pub length: u32,
}

/// A finished bundle: its plaintext, and each file in it in order.
pub struct Bundle {
    /// The files' bytes, back to back; wiped when dropped.
    pub bytes: Zeroizing<Vec<u8>>,
    /// Where each file sits.
    pub members: Vec<Member>,
}

impl std::fmt::Debug for Bundle {
    /// A bundle's bytes are tenant content, so only its size and members are told.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bundle")
            .field("size", &self.bytes.len())
            .field("members", &self.members)
            .finish()
    }
}

/// Builds bundles from small files in the order they are given.
#[derive(Debug, Default)]
pub struct Packer {
    open: Option<Bundle>,
}

impl Packer {
    /// Packs `bytes` as the file at `path`, answering the bundle finished to
    /// make room for it, if one was.
    ///
    /// # Errors
    /// The file is empty or too large to pack.
    pub fn add(&mut self, path: String, bytes: &[u8]) -> Result<Option<Bundle>> {
        let length = u32::try_from(bytes.len())
            .ok()
            .filter(|length| packs(u64::from(*length)))
            .ok_or_else(|| refused("a packed file is empty or too large"))?;
        let held = self.open.as_ref().map_or(0, |open| open.bytes.len());
        let finished = if u64::try_from(held + bytes.len()).unwrap_or(u64::MAX) > BUNDLE_BYTES {
            self.open.take()
        } else {
            None
        };
        let open = self.open.get_or_insert_with(|| Bundle {
            bytes: Zeroizing::new(Vec::new()),
            members: Vec::new(),
        });
        // A bundle holds at most `BUNDLE_BYTES`, so its offsets fit `u32`.
        let offset = u32::try_from(open.bytes.len())
            .map_err(|_past_u32| refused("a bundle outgrew its offsets"))?;
        open.bytes.extend_from_slice(bytes);
        open.members.push(Member {
            path,
            offset,
            length,
        });
        Ok(finished)
    }

    /// Finishes the open bundle, if any file is in it.
    pub const fn finish(&mut self) -> Option<Bundle> {
        self.open.take()
    }
}

#[cfg(test)]
#[path = "bundle_tests.rs"]
mod tests;
