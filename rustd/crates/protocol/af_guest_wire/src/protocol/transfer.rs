//! The wire of a tree crossing: a direct streaming import (`fs/import_stream`)
//! unpacked entry by entry with zero tar spool, and an export opened and read
//! in chunks to its end.
//!
//! A tree of any size crosses because no one message carries it: each file's
//! content rides in chunks cut to fit the link's frame, and sparse holes cross
//! as explicit hole advances rather than runs of zero bytes.

use std::borrow::Cow;

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::base64_bytes;

/// `fs/import_stream`: stream entries directly onto the workspace with zero spool.
pub const METHOD_IMPORT_STREAM: &str = "fs/import_stream";
/// `fs/export_open`: pack workspace paths into an export stream.
pub const METHOD_EXPORT_OPEN: &str = "fs/export_open";
/// `fs/export_read`: read one chunk of a packed export stream.
pub const METHOD_EXPORT_READ: &str = "fs/export_read";
/// `fs/transfer_drop`: give up a transfer the client will not finish.
pub const METHOD_TRANSFER_DROP: &str = "fs/transfer_drop";

/// The most raw bytes one chunk carries in a frame of `frame` bytes.
///
/// Base64 writes four bytes for every three, and half the frame is left to
/// the envelope, so a chunk fits whatever frame a link's starter chose.
#[must_use]
pub const fn transfer_chunk_bytes(frame: usize) -> usize {
    let chunk = frame / 2 / 4 * 3;
    if chunk == 0 { 1 } else { chunk }
}

/// One entry's kind on a streaming import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportEntryKind<'a> {
    /// A directory created under the import root; its mode lands deepest-first on commit.
    Directory,
    /// A regular file whose bytes arrive in following `Chunk` and `Hole` frames.
    File {
        /// Exact logical byte length the stream must account for before the next entry or commit.
        size: u64,
    },
    /// A relative symbolic link that stays inside the workspace.
    Symlink {
        /// Link target, relative to the link's own directory.
        target: Cow<'a, str>,
    },
    /// A hard link to an earlier entry inside the import root.
    Hardlink {
        /// Target path relative to the import root.
        source: Cow<'a, str>,
    },
}

/// `fs/import_stream` frames: opened, fed entry by entry, then committed or aborted.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum ImportStreamParams<'a> {
    /// Start a direct streaming import under `at`.
    Open {
        /// Where the stream unpacks, inside the workspace; made when absent.
        at: Cow<'a, str>,
        /// When true, wipe existing entries under `at` on open and wipe all partial
        /// writes under `at` if the stream aborts or fails.
        clean_target: bool,
    },
    /// Declare the next entry to create; closes any prior open file first.
    Entry {
        /// Transfer returned by `Open`.
        transfer_id: u64,
        /// Path relative to the transfer's `at` root.
        path: Cow<'a, str>,
        /// Unix mode bits; set-id bits are stripped by the guest.
        mode: u32,
        /// Entry type and its associated size or link target.
        entry: ImportEntryKind<'a>,
    },
    /// Append data bytes to the currently open regular file.
    Chunk {
        /// Transfer returned by `Open`.
        transfer_id: u64,
        /// Non-empty payload bytes.
        #[serde(with = "base64_bytes")]
        data: Bytes,
    },
    /// Advance the currently open regular file by `bytes` of sparse zeros without
    /// writing zero blocks on disk.
    Hole {
        /// Transfer returned by `Open`.
        transfer_id: u64,
        /// Number of zero bytes to seek past.
        bytes: u64,
    },
    /// Finalize the last open file, apply deferred directory modes deepest-first,
    /// and return [`crate::Imported`].
    Commit {
        /// Transfer returned by `Open`.
        transfer_id: u64,
    },
    /// Discard an in-flight streaming import and remove partial writes.
    Abort {
        /// Transfer returned by `Open`.
        transfer_id: u64,
    },
}

/// `fs/import_stream` (`Open`) and `fs/export_open` result.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TransferOpened {
    /// The number later frames name the transfer by.
    pub transfer_id: u64,
}

/// `fs/transfer_drop` parameters.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TransferParams {
    /// The transfer.
    pub transfer_id: u64,
}

/// `fs/export_open` parameters.
#[derive(Debug, Serialize, Deserialize)]
pub struct ExportOpenParams<'a> {
    /// The paths to pack, inside the workspace, each with what is below it.
    pub paths: Vec<Cow<'a, str>>,
}

/// `fs/export_read` parameters.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ExportReadParams {
    /// The transfer.
    pub transfer_id: u64,
    /// Where in the stream to read from.
    pub offset: u64,
}

/// `fs/export_read` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportChunk {
    /// The chunk.
    #[serde(with = "base64_bytes")]
    pub data: Bytes,
    /// Whether the stream ends with it; the guest agent has then forgotten the
    /// transfer.
    pub end: bool,
}
