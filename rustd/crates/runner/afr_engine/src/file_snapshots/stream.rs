//! A saved tree streamed directly from a chunk source into the guest agent's
//! `fs/import_stream` with zero host or guest archive spool.
//!
//! ```text
//!   tree ─► room? ─► fs/import_stream(Open) ─► Ahead(READ_WINDOW) ─► Entry/Chunk/Hole ─► Commit
//! ```
//!
//! Objects are fetched a window ahead ([`Ahead`]) and decrypted plaintext slices
//! stream directly over the guest link in bounded frames. All-zero blocks cross
//! as sparse [`GuestAgent::import_stream_hole`] advances. Any error mid-stream
//! aborts the guest transfer so partial files are wiped cleanly.

use std::borrow::Cow;
use std::io;

use af_chunk_store::{ChunkSource, Resolved};
use af_guest_wire::protocol::{ImportEntryKind, transfer_chunk_bytes};
use af_wire::durable_task::{CheckpointContent, CheckpointEntry};
use afr_guest_client::GuestAgent;
use bytes::Bytes;

use super::WHOLE;
use super::ahead::Ahead;
use super::byte_count;
use super::pack::{SHORT_FILE, invalid};
use crate::error::Result;

/// The modes a restored entry lands with: a tree saves only whether a file
/// is executable.
const DIRECTORY_MODE: u32 = 0o755;
const FILE_MODE: u32 = 0o644;
const EXECUTABLE_MODE: u32 = 0o755;
const LINK_MODE: u32 = 0o777;
/// Block size used to detect sparse zero runs when streaming file payloads.
const HOLE_SCAN_BYTES: usize = 64 * 1024;
/// Why a tree is not one this sandbox's disk takes.
const PAST_DISK: &str = "the saved tree is larger than the disk the run was granted";

/// Verifies that `tree`'s claimed file bytes fit within `room`, before any
/// chunk is fetched or the workspace is touched.
///
/// # Errors
/// The tree claims more bytes than `room`.
pub(super) fn check_room(tree: &Resolved, room: u64) -> Result<()> {
    let claimed = tree
        .entries()
        .values()
        .filter_map(|entry| match entry {
            CheckpointEntry::File(file) => Some(file.size),
            CheckpointEntry::Directory { .. }
            | CheckpointEntry::Symlink { .. }
            | CheckpointEntry::Remove { .. } => None,
        })
        .fold(0_u64, u64::saturating_add);
    if claimed > room {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, PAST_DISK).into());
    }
    Ok(())
}

/// Streams `tree` directly from `source` into `agent` via `fs/import_stream`
/// with zero intermediate archive spool on host or guest.
///
/// # Errors
/// The tree exceeds `room`, an object fails to read or authenticate, a file's
/// bytes do not match its declared size, or the guest agent refuses an entry.
pub(super) async fn stream_into(
    tree: &Resolved,
    source: &dyn ChunkSource,
    agent: &dyn GuestAgent,
    room: u64,
) -> Result<()> {
    check_room(tree, room)?;
    let transfer_id = agent.import_stream_open(WHOLE, true).await?;
    let chunk_limit = transfer_chunk_bytes(agent.sizes().max_frame_bytes).max(1);
    if let Err(failure) = send_entries(tree, source, agent, transfer_id, chunk_limit).await {
        let _aborted = agent.import_stream_abort(transfer_id).await;
        return Err(failure);
    }
    agent.import_stream_commit(transfer_id).await?;
    Ok(())
}

async fn send_entries(
    tree: &Resolved,
    source: &dyn ChunkSource,
    agent: &dyn GuestAgent,
    transfer_id: u64,
    chunk_limit: usize,
) -> Result<()> {
    let mut ahead = Ahead::new(tree, source);
    for (path, entry) in tree.entries() {
        match entry {
            CheckpointEntry::Directory { .. } => {
                agent
                    .import_stream_entry(
                        transfer_id,
                        path,
                        DIRECTORY_MODE,
                        ImportEntryKind::Directory,
                    )
                    .await?;
            }
            CheckpointEntry::Symlink { target, .. } => {
                agent
                    .import_stream_entry(
                        transfer_id,
                        path,
                        LINK_MODE,
                        ImportEntryKind::Symlink {
                            target: Cow::Borrowed(target.as_str()),
                        },
                    )
                    .await?;
            }
            CheckpointEntry::File(file) => {
                let mode = if file.executable {
                    EXECUTABLE_MODE
                } else {
                    FILE_MODE
                };
                agent
                    .import_stream_entry(
                        transfer_id,
                        path,
                        mode,
                        ImportEntryKind::File { size: file.size },
                    )
                    .await?;
                send_file_content(
                    &file.content,
                    file.size,
                    &mut ahead,
                    agent,
                    transfer_id,
                    chunk_limit,
                )
                .await?;
            }
            CheckpointEntry::Remove { .. } => {}
        }
    }
    Ok(())
}

async fn send_file_content(
    content: &CheckpointContent,
    expected_size: u64,
    ahead: &mut Ahead<'_>,
    agent: &dyn GuestAgent,
    transfer_id: u64,
    chunk_limit: usize,
) -> Result<()> {
    let mut left = expected_size;
    match content {
        CheckpointContent::Chunked { objects } => {
            for object in objects {
                let bytes = ahead.chunk(object).await?;
                left = left
                    .checked_sub(byte_count(bytes.len()))
                    .ok_or_else(|| invalid(SHORT_FILE))?;
                send_bytes(bytes.as_slice(), agent, transfer_id, chunk_limit).await?;
            }
        }
        CheckpointContent::Packed {
            bundle_object_id,
            offset,
            length,
        } => {
            let bytes = ahead.slice(bundle_object_id, *offset, *length).await?;
            left = left
                .checked_sub(byte_count(bytes.len()))
                .ok_or_else(|| invalid(SHORT_FILE))?;
            send_bytes(bytes.as_slice(), agent, transfer_id, chunk_limit).await?;
        }
    }
    if left != 0 {
        return Err(invalid(SHORT_FILE));
    }
    Ok(())
}

async fn send_bytes(
    bytes: &[u8],
    agent: &dyn GuestAgent,
    transfer_id: u64,
    chunk_limit: usize,
) -> Result<()> {
    let block = chunk_limit.clamp(1, HOLE_SCAN_BYTES);
    let mut pending_hole = 0_u64;
    let mut pending_data: Vec<u8> = Vec::with_capacity(chunk_limit);
    for slice in bytes.chunks(block) {
        if slice.iter().all(|&byte| byte == 0) {
            if !pending_data.is_empty() {
                agent
                    .import_stream_chunk(
                        transfer_id,
                        Bytes::from(std::mem::replace(
                            &mut pending_data,
                            Vec::with_capacity(chunk_limit),
                        )),
                    )
                    .await?;
            }
            pending_hole = pending_hole.saturating_add(byte_count(slice.len()));
        } else {
            if pending_hole > 0 {
                agent
                    .import_stream_hole(transfer_id, std::mem::take(&mut pending_hole))
                    .await?;
            }
            if pending_data.is_empty() && slice.len() == chunk_limit {
                agent
                    .import_stream_chunk(transfer_id, Bytes::copy_from_slice(slice))
                    .await?;
                continue;
            }
            if pending_data.len() + slice.len() > chunk_limit {
                agent
                    .import_stream_chunk(
                        transfer_id,
                        Bytes::from(std::mem::replace(
                            &mut pending_data,
                            Vec::with_capacity(chunk_limit),
                        )),
                    )
                    .await?;
            }
            pending_data.extend_from_slice(slice);
            if pending_data.len() >= chunk_limit {
                agent
                    .import_stream_chunk(
                        transfer_id,
                        Bytes::from(std::mem::replace(
                            &mut pending_data,
                            Vec::with_capacity(chunk_limit),
                        )),
                    )
                    .await?;
            }
        }
    }
    if !pending_data.is_empty() {
        agent
            .import_stream_chunk(transfer_id, Bytes::from(pending_data))
            .await?;
    }
    if pending_hole > 0 {
        agent.import_stream_hole(transfer_id, pending_hole).await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/stream.rs"]
mod tests;
