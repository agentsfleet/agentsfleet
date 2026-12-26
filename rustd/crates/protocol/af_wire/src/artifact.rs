//! A completed reply can name independently stored files in first-reference order.
use crate::memory::INDEXED_TEXT_MAX_BYTES;
use serde::{Deserialize, Serialize};

/// Keep guest capture independent of storage and within a one MiB guest read.
pub const BLOCK_BYTES: u64 = 1024 * 1024;

/// Use the checkpoint width for equal-size, non-final R2 parts (minimum 5 MiB).
pub const PART_BYTES: u64 = crate::durable_task::CHECKPOINT_OBJECT_BYTES;

/// R2 supports 10,000 parts. Each request shares a runner frame with a JSON
/// header (three u64 fields and the action fit below 256 bytes).
// limit: FS04
const MAX_PARTS: u64 = 10_000;
/// Largest deliverable file under both the bucket and runner frame limits.
// limit: FS04
pub const MAX_FILE_BYTES: u64 = MAX_PARTS * (crate::protocol::MESSAGE_BYTES_MAX as u64 - 256);

/// Use larger equal-size parts only when the file would exceed R2's part count.
#[must_use]
pub fn part_bytes(size: u64) -> u64 {
    PART_BYTES.max(size.div_ceil(MAX_PARTS))
}

/// Screenshots fit the browser tool's existing media transport.
// limit: TL25
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Metadata bound to a single reported answer. No payload enters the report.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Original answer position.
    #[garde(range(max = 9_223_372_036_854_775_807_u64))]
    pub slot: u64,
    /// Successful producing tool.
    #[garde(range(min = 1, max = 9_223_372_036_854_775_807_u64))]
    pub call_number: u64,
    /// Full path from the answer. A turn's files are unique by it, in an index
    /// that holds a `uuid` and an eight-byte number beside it.
    #[garde(length(bytes, min = 12, max = INDEXED_TEXT_MAX_BYTES))]
    pub reference: String,
    /// Original file size within the storage and wire limits.
    #[garde(range(max = MAX_FILE_BYTES))]
    pub size_bytes: u64,
    /// Digest of the entire verified version.
    #[garde(pattern(r"^[0-9a-f]{64}$"))]
    pub sha256: String,
}

/// Prefix of a runner request, terminated by LF and followed by raw payload.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    /// Issued run fence.
    pub fencing_token: u64,
    /// Report position.
    pub slot: u64,
    /// Operation and optional start of the next block.
    pub action: Action,
}

/// Requests operate on an already bound file.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Resume at the authoritative cursor.
    Probe,
    /// Publish the next contiguous block.
    Append(u64),
    /// Retries exhausted. Keep the local copy for a user retry.
    Interrupt,
}

/// Result of a runner operation.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Verified prefix length.
    pub received_bytes: u64,
    /// File lifecycle.
    pub state: State,
}

/// Status shared by the worker and chat.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for a committed report.
    Preparing,
    /// Eligible for the next block.
    Uploading,
    /// Verified and available.
    Ready,
    /// Waiting for an explicit retry.
    Interrupted,
    /// Explicitly cancelled.
    Cancelled,
    /// Local staging window passed.
    Expired,
}

/// A user action on one unfinished transfer.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Discard the transfer.
    Cancel,
    /// Wake a paused transfer.
    Retry,
}

/// Reader-visible binding. No storage addresses or runner credentials.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    /// Opaque identifier used only in the parent turn.
    pub id: String,
    /// Exact link or image destination in this answer.
    pub reference: String,
    /// Verified number of bytes.
    pub size_bytes: u64,
    /// Digest of the original version.
    pub sha256: String,
    /// Whether the bucket write has been verified.
    pub available: bool,
    /// Current state and durable byte offset.
    pub progress: Progress,
}

/// Linux's longest name of one file or folder.
/// Linux `NAME_MAX`: longest single path component (folder, file, or Git ref segment).
// limit: FS05
pub const NAME_MAX_BYTES: usize = 255;

/// Return a normalized relative path without accepting paths in private namespaces.
///
/// How long the whole reference may be is [`Manifest`]'s to say.
#[must_use]
pub fn relative(reference: &str) -> Option<&str> {
    let path = reference.strip_prefix("/workspace/")?;
    if path.contains(['\\', '%', '?', '#', ':']) || path.chars().any(char::is_control) {
        return None;
    }
    for part in path.split('/') {
        let lower = part.to_ascii_lowercase();
        if part.is_empty()
            || part.len() > NAME_MAX_BYTES
            || part.trim() != part
            || part.starts_with('.')
            || matches!(
                lower.as_str(),
                "id_rsa" | "id_ed25519" | "credentials" | "secrets" | "node_modules"
            )
            || matches!(
                lower.rsplit_once('.').map(|(_, ext)| ext),
                Some("pem" | "key" | "env" | "p12" | "pfx")
            )
        {
            return None;
        }
    }
    Some(path)
}

impl std::fmt::Debug for Manifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Manifest")
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn refuses_unsafe_destinations() {
        for path in [
            "../other",
            ".git/config",
            "a/.env",
            "a//x",
            "a%2fx",
            "x\\y",
            "x.key",
            "a?b",
            ".agentsfleet/uploads/x",
        ] {
            assert!(super::relative(&format!("/workspace/{path}")).is_none());
        }
        assert_eq!(
            super::relative("/workspace/東京 notes.csv"),
            Some("東京 notes.csv")
        );
    }
}
