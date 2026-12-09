//! A saved tree read out of a chunk source and streamed directly into a
//! sandbox's workspace via `fs/import_stream`, with zero host or guest spool.
//!
//! ```text
//!   environment? ─► tree ─► generation? ─► room? ─► renew ─► import_stream   snapshots
//!   environment? ─► tree ─► generation? ─► room? ─► empty? ─► import_stream  none
//! ```
//!
//! Both paths validate environment, generation, and granted disk capacity
//! before reading any object or touching the workspace. If streaming fails
//! mid-restore, `fs/import_stream` aborts and wipes partial writes on the guest.

use std::io;
use std::path::Path;

use af_chunk_store::{ChunkSource, Resolved};
use afr_guest_client::GuestAgent;

use super::{WHOLE, stream};
use crate::engine::{Sandbox, SnapshotRef};
use crate::error::{Result, SnapshotRefusal, snapshot_refused};

/// Why a restore into a sandbox with no snapshots was refused.
const NOT_EMPTY: &str = "a restore lands only in an empty workspace";

/// The tree `snapshot` saved into `source`, once it matches `sandbox`'s
/// environment, the generation `source` holds, and `sandbox`'s granted disk.
///
/// # Errors
/// Another kind of root, another generation, missing tree, or a tree claiming
/// more bytes than `sandbox`'s granted disk.
pub(super) async fn prepare(
    sandbox: &dyn Sandbox,
    snapshot: &SnapshotRef,
    source: &dyn ChunkSource,
) -> Result<Resolved> {
    snapshot.restores_on(sandbox.environment())?;
    let stored = source.tree(snapshot.id()).await?;
    if stored.generation != snapshot.generation() {
        return Err(snapshot_refused(SnapshotRefusal::Generation));
    }
    stream::check_room(&stored.tree, disk_bytes(sandbox))?;
    Ok(stored.tree)
}

/// Streams `tree` directly from `source` into `agent` over `fs/import_stream`.
///
/// # Errors
/// An object would not read, a file's bytes do not match its declared size, or
/// the guest agent refused the stream.
pub(super) async fn stream_into(
    sandbox: &dyn Sandbox,
    agent: &dyn GuestAgent,
    tree: &Resolved,
    source: &dyn ChunkSource,
) -> Result<()> {
    stream::stream_into(tree, source, agent, disk_bytes(sandbox)).await
}

/// Replaces `sandbox`'s workspace with what `snapshot` saved into `source`.
///
/// A sandbox whose engine offers snapshots restores through them, which renew
/// it and read its egress plan back. One with none streams the tree directly
/// into an empty workspace with zero archive spool on host or guest.
///
/// # Errors
/// As [`crate::Snapshots::restore_from`]; with no snapshots, the workspace
/// already holds an entry, refused before any chunk is read.
pub async fn restore_workspace(
    sandbox: &dyn Sandbox,
    _spools: &Path,
    snapshot: &SnapshotRef,
    source: &dyn ChunkSource,
) -> Result<()> {
    if let Some(snapshots) = sandbox.snapshots() {
        return snapshots.restore_from(snapshot, source).await;
    }
    let tree = prepare(sandbox, snapshot, source).await?;
    let agent = sandbox.agent();
    let listed = agent.list_dir(WHOLE).await?;
    if !listed.entries.is_empty() || listed.truncated {
        return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, NOT_EMPTY).into());
    }
    stream_into(sandbox, agent, &tree, source).await
}

/// The disk `sandbox` was granted: what a restored tree lands on.
fn disk_bytes(sandbox: &dyn Sandbox) -> u64 {
    sandbox.granted().limits().disk_bytes
}
