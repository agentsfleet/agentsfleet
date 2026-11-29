//! A quiesce's tar stream read as the changes a store publishes.
//!
//! ```text
//!   quiesce spool ─► entries in stream order, each file's chunks after it
//! ```
//!
//! The stream is read on a blocking thread and handed across a one-slot
//! channel, so a reader holds at most a chunk or two of plaintext. A second
//! name of a file, packed as a link to its first, is read again from where
//! the first sits in the spool: each name is saved as a file of its own, and
//! its bytes count against the room the stream is held to.

use std::collections::HashMap;
use std::convert::identity;
use std::fs::File;
use std::io::{self, Read, Seek as _, SeekFrom};
use std::path::{Component, Path, PathBuf};

use af_chunk_store::{Change, ChunkKey};
use af_wire::durable_task::{CHECKPOINT_OBJECT_BYTES, CheckpointEntry, CheckpointFile};
use futures_util::{StreamExt as _, stream::BoxStream};
use tar::{Archive, EntryType};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use super::{byte_count, headers};
use crate::error::Result;

/// The permission bits that make a file executable.
const EXECUTABLE: u32 = 0o111;
/// Why a stream or a saved tree is not one a restore lands.
const NOT_RELATIVE: &str = "an entry's name leaves the workspace or is not UTF-8";
const UNKNOWN_LINK: &str = "a second name links to no file packed before it";
pub(super) const SHORT_FILE: &str = "a file's bytes do not add up to its size";

/// The stream's reader, and the thread reading it.
type Reading = (mpsc::Receiver<Change>, JoinHandle<Result<()>>);

/// A file the stream packed, as a later name of it reads it again: where its
/// header sits in the spool, its size and whether it is executable.
#[derive(Debug, Clone, Copy)]
struct Packed {
    header: u64,
    size: u64,
    executable: bool,
}

/// Every change the tar stream at `spool` holds, from the first, the content
/// its files claim held to `room`; the stream ends with the read's failure,
/// if it had one.
pub(super) fn changes(spool: PathBuf, room: u64) -> BoxStream<'static, Result<Change>> {
    let (send, receive) = mpsc::channel(1);
    let reading = tokio::task::spawn_blocking(move || {
        read(&spool, room, &mut |change| {
            send.blocking_send(change).is_ok()
        })
    });
    futures_util::stream::unfold(Some((receive, reading)), next).boxed()
}

/// The read's next change; once it is done, its failure, if it had one.
async fn next(state: Option<Reading>) -> Option<(Result<Change>, Option<Reading>)> {
    let (mut receive, reading) = state?;
    if let Some(change) = receive.recv().await {
        return Some((Ok(change), Some((receive, reading))));
    }
    // A read that panicked ends the stream as one that failed.
    let read = reading.await.map_err(crate::Error::from).and_then(identity);
    read.err().map(|failure| (Err(failure), None))
}

/// Hands `emit` each entry of the stream at `spool`, each file's chunks
/// after it; stops, with no error, once `emit` answers that nothing reads on.
/// A stream whose files claim more than `room`, holes and every second name
/// included, is refused: every byte read is a chunk a store takes. So is one
/// whose extension records [`headers::check`] refuses, before tar reads any.
fn read(spool: &Path, room: u64, emit: &mut dyn FnMut(Change) -> bool) -> Result<()> {
    headers::check(&mut File::open(spool)?)?;
    let mut archive = Archive::new(File::open(spool)?);
    let mut packed: HashMap<String, Packed> = HashMap::new();
    let mut claimed = 0_u64;
    for entry in archive.entries()? {
        let mut entry = entry?;
        claim(&mut claimed, entry.size(), room)?;
        let path = relative(&entry.path()?)?;
        let kind = entry.header().entry_type();
        let reads_on = match kind {
            EntryType::Directory => emit(Change::Entry(CheckpointEntry::Directory { path })),
            EntryType::Symlink => {
                let target = named(entry.link_name()?.as_deref())?.to_owned();
                emit(Change::Entry(CheckpointEntry::Symlink { path, target }))
            }
            EntryType::Link => {
                let first = relative(Path::new(named(entry.link_name()?.as_deref())?))?;
                let first = *packed.get(&first).ok_or_else(|| invalid(UNKNOWN_LINK))?;
                claim(&mut claimed, first.size, room)?;
                again(spool, first, &path, emit)?
            }
            EntryType::Regular | EntryType::GNUSparse | EntryType::Continuous => {
                let first = Packed {
                    header: entry.raw_header_position(),
                    size: entry.size(),
                    executable: entry.header().mode()? & EXECUTABLE != 0,
                };
                packed.insert(path.clone(), first);
                file(&mut entry, &path, first.executable, emit)?
            }
            // A socket, a pipe or a device: nothing a tree carries.
            _other => true,
        };
        if !reads_on {
            return Ok(());
        }
    }
    Ok(())
}

/// Adds `size` to what the stream has `claimed`, refused past `room`.
fn claim(claimed: &mut u64, size: u64, room: u64) -> Result<()> {
    *claimed = claimed.saturating_add(size);
    if *claimed > room {
        return Err(io::Error::from(io::ErrorKind::FileTooLarge).into());
    }
    Ok(())
}

/// Reads the file packed as `first` again, from its own header in `spool`,
/// saved as `path`. The entry found there is the one the first read took, so
/// it holds the size that read found.
fn again(
    spool: &Path,
    first: Packed,
    path: &str,
    emit: &mut dyn FnMut(Change) -> bool,
) -> Result<bool> {
    let mut at = File::open(spool)?;
    at.seek(SeekFrom::Start(first.header))?;
    let mut archive = Archive::new(at);
    let mut entry = archive
        .entries()?
        .next()
        .ok_or_else(|| invalid(UNKNOWN_LINK))??;
    if entry.size() != first.size {
        return Err(invalid(UNKNOWN_LINK));
    }
    file(&mut entry, path, first.executable, emit)
}

/// Hands `emit` the file entry `content` is, then its chunks; whether a
/// reader still reads on.
fn file<R: Read>(
    content: &mut tar::Entry<'_, R>,
    path: &str,
    executable: bool,
    emit: &mut dyn FnMut(Change) -> bool,
) -> Result<bool> {
    let size = content.size();
    let listed = CheckpointFile {
        path: path.to_owned(),
        executable,
        size,
        objects: Vec::new(),
    };
    if !emit(Change::Entry(CheckpointEntry::File(listed))) {
        return Ok(false);
    }
    let (mut index, mut left) = (0, size);
    while left > 0 {
        let span = left.min(CHECKPOINT_OBJECT_BYTES);
        let mut bytes = Zeroizing::new(Vec::with_capacity(usize::try_from(span).unwrap_or(0)));
        content.by_ref().take(span).read_to_end(&mut bytes)?;
        if byte_count(bytes.len()) != span {
            return Err(invalid(SHORT_FILE));
        }
        let key = ChunkKey::File {
            path: path.to_owned(),
            index,
        };
        if !emit(Change::Chunk { key, bytes }) {
            return Ok(false);
        }
        (index, left) = (index + 1, left - span);
    }
    Ok(true)
}

/// `path` as a workspace-relative name, its parts joined by `/`.
fn relative(path: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                parts.push(part.to_str().ok_or_else(|| invalid(NOT_RELATIVE))?);
            }
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err(invalid(NOT_RELATIVE));
            }
        }
    }
    if parts.is_empty() {
        return Err(invalid(NOT_RELATIVE));
    }
    Ok(parts.join("/"))
}

/// A link's target as UTF-8.
fn named(target: Option<&Path>) -> Result<&str> {
    target
        .and_then(Path::to_str)
        .ok_or_else(|| invalid(NOT_RELATIVE))
}

/// A stream or a tree no restore lands, saying why.
pub(super) fn invalid(why: &'static str) -> crate::Error {
    io::Error::new(io::ErrorKind::InvalidData, why).into()
}

#[cfg(test)]
#[path = "tests/pack.rs"]
mod tests;
