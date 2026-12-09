//! A saved tree packed into the tar stream a guest agent's import takes.
//!
//! ```text
//!   tree ─► room? ─► entries, each file's objects read a window ahead ─► channel
//!   blocking thread: channel ─► tar builder ─► spool, handed back from its start
//! ```
//!
//! The objects are read a window ahead ([`Ahead`]) on the runtime, and the
//! spool is written on a blocking thread across a one-slot channel, so no
//! runtime thread waits on the disk and the restore holds a window of
//! plaintext and a chunk in hand, no more. A tree whose files claim more than
//! the disk the run was granted is refused before any object is read: every
//! name, a second name of one file too, lands as a file of its own.

use std::convert::identity;
use std::fs::File;
use std::io::{self, Read, Seek as _};
use std::path::Path;

use af_chunk_store::{ChunkSource, Resolved};
use af_wire::durable_task::{CheckpointContent, CheckpointEntry};
use tar::{Builder, EntryType, Header};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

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
/// Why a tree is not one this sandbox's disk takes.
const PAST_DISK: &str = "the saved tree is larger than the disk the run was granted";

/// One step of a tree on its way to the spool.
enum Piece {
    Directory(String),
    Symlink {
        path: String,
        target: String,
    },
    /// A file whose content is the [`Piece::Bytes`] that follow it.
    File {
        path: String,
        executable: bool,
        size: u64,
    },
    Bytes(Zeroizing<Vec<u8>>),
}

/// Packs `tree` into a fresh spool under `spools`, each file's objects read
/// from `source` a window ahead and written in order, and hands the spool
/// back from its start.
///
/// # Errors
/// The tree's files claim more than `room`, refused before any object is
/// read; an object would not read; a file's objects do not add up to its
/// size; or the spool would not write.
pub(super) async fn pack(
    tree: &Resolved,
    source: &dyn ChunkSource,
    spools: &Path,
    room: u64,
) -> Result<File> {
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
    let spools = spools.to_owned();
    let (pieces, taken) = mpsc::channel(1);
    let writing = tokio::task::spawn_blocking(move || write(&spools, taken));
    let sent = send_tree(tree, source, &pieces).await;
    drop(pieces);
    let written = writing.await.map_err(crate::Error::from).and_then(identity);
    sent?;
    written
}

/// Hands `send` every entry of `tree`, each file's objects after it; stops,
/// with no error, once the writer is gone, which says why itself.
async fn send_tree(
    tree: &Resolved,
    source: &dyn ChunkSource,
    send: &mpsc::Sender<Piece>,
) -> Result<()> {
    let mut ahead = Ahead::new(tree, source);
    for (path, entry) in tree.entries() {
        let path = path.clone();
        let (piece, content) = match entry {
            CheckpointEntry::Directory { .. } => (Piece::Directory(path), None),
            CheckpointEntry::Symlink { target, .. } => {
                let target = target.clone();
                (Piece::Symlink { path, target }, None)
            }
            CheckpointEntry::File(file) => {
                let (executable, size) = (file.executable, file.size);
                let piece = Piece::File {
                    path,
                    executable,
                    size,
                };
                (piece, Some(&file.content))
            }
            // A resolved tree has applied every removal.
            CheckpointEntry::Remove { .. } => continue,
        };
        if send.send(piece).await.is_err() || !send_bytes(content, &mut ahead, send).await? {
            return Ok(());
        }
    }
    Ok(())
}

/// Hands `send` the bytes `content` holds, in order; whether the writer
/// still takes them.
async fn send_bytes(
    content: Option<&CheckpointContent>,
    ahead: &mut Ahead<'_>,
    send: &mpsc::Sender<Piece>,
) -> Result<bool> {
    match content {
        None => Ok(true),
        Some(CheckpointContent::Chunked { objects }) => {
            for object in objects {
                if send
                    .send(Piece::Bytes(ahead.chunk(object).await?))
                    .await
                    .is_err()
                {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Some(CheckpointContent::Packed {
            bundle_object_id,
            offset,
            length,
        }) => {
            let bytes = ahead.slice(bundle_object_id, *offset, *length).await?;
            Ok(send.send(Piece::Bytes(bytes)).await.is_ok())
        }
    }
}

/// Writes every piece `pieces` brings into a tar stream in a fresh spool
/// under `spools`, and hands it back from its start.
fn write(spools: &Path, mut pieces: mpsc::Receiver<Piece>) -> Result<File> {
    let mut builder = Builder::new(tempfile::tempfile_in(spools)?);
    while let Some(piece) = pieces.blocking_recv() {
        let mut header = Header::new_gnu();
        header.set_size(0);
        match piece {
            Piece::Directory(path) => {
                header.set_entry_type(EntryType::Directory);
                header.set_mode(DIRECTORY_MODE);
                builder.append_data(&mut header, path, io::empty())?;
            }
            Piece::Symlink { path, target } => {
                header.set_entry_type(EntryType::Symlink);
                header.set_mode(LINK_MODE);
                builder.append_link(&mut header, path, target)?;
            }
            Piece::File {
                path,
                executable,
                size,
            } => {
                header.set_entry_type(EntryType::Regular);
                header.set_mode(if executable {
                    EXECUTABLE_MODE
                } else {
                    FILE_MODE
                });
                header.set_size(size);
                let content = Content {
                    pieces: &mut pieces,
                    left: size,
                    chunk: Zeroizing::new(Vec::new()),
                    taken: 0,
                };
                builder.append_data(&mut header, path, content)?;
            }
            // Bytes no file claimed: a file's objects past its size.
            Piece::Bytes(_) => return Err(invalid(SHORT_FILE)),
        }
    }
    let mut spool = builder.into_inner()?;
    spool.rewind()?;
    Ok(spool)
}

/// One file's content as the pieces after its entry bring it: exactly the
/// size its entry claims, or a failure.
struct Content<'a> {
    pieces: &'a mut mpsc::Receiver<Piece>,
    /// What the file is still owed, beyond `chunk`.
    left: u64,
    chunk: Zeroizing<Vec<u8>>,
    /// How much of `chunk` was read.
    taken: usize,
}

impl Read for Content<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.taken == self.chunk.len() {
            if self.left == 0 {
                return Ok(0);
            }
            let Some(Piece::Bytes(bytes)) = self.pieces.blocking_recv() else {
                return Err(io::Error::new(io::ErrorKind::InvalidData, SHORT_FILE));
            };
            self.left = self
                .left
                .checked_sub(byte_count(bytes.len()))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, SHORT_FILE))?;
            (self.chunk, self.taken) = (bytes, 0);
        }
        let held = self.chunk.get(self.taken..).unwrap_or_default();
        let copied = held.len().min(buf.len());
        buf.get_mut(..copied)
            .unwrap_or_default()
            .copy_from_slice(held.get(..copied).unwrap_or_default());
        self.taken += copied;
        Ok(copied)
    }
}

#[cfg(test)]
#[path = "tests/stream.rs"]
mod tests;
