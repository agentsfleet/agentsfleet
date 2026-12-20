//! Workspace tree transfers: direct streaming unpack (`fs/import_stream`) with
//! zero guest archive buffer, and streaming tar exports for reads and quiesce
//! walks through [`af_guest_wire::tree`] over the workspace handle.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};

use super::{Workspace, still_open};
use af_guest_wire::error::Result;
use af_guest_wire::protocol::transfer_chunk_bytes;
use af_guest_wire::tree::{self, QuiesceWalk, Quiesces, SecondNames, StreamUnpacker, Tracker};

/// A streaming tar export: its chunk receiver and the OS thread packing into it.
pub(in crate::server) type ExportStream = (Receiver<Result<Vec<u8>>>, std::thread::JoinHandle<()>);

impl Workspace {
    /// The workspace path an import unpacks under, refused before any entry
    /// arrives when it leaves the workspace.
    pub(in crate::server) fn import_root(&self, at: &str) -> Result<PathBuf> {
        Ok(self.inside(at)?.to_owned())
    }

    /// Opens a direct streaming unpack under `at` inside the workspace with
    /// zero intermediate archive file on disk.
    pub(in crate::server) fn open_import_stream(
        &self,
        at: &Path,
        clean_target: bool,
    ) -> Result<StreamUnpacker> {
        let dir = self.dir.try_clone()?;
        StreamUnpacker::open(
            dir,
            at.to_path_buf(),
            clean_target,
            Arc::clone(&self.closed),
        )
    }

    /// Packs `paths`, and everything below each, as a tar stream on a thread
    /// of its own, handed over in chunks of at most `chunk_bytes`. The
    /// channel holds one chunk, so the pack runs no further ahead than its
    /// reader and nothing is buffered to disk: a workspace of any size exports
    /// into no space of its own. The stream ends when the channel closes; a
    /// pack that failed says why as its last item.
    ///
    /// # Errors
    /// A path that leaves the workspace, refused before anything is packed.
    pub(in crate::server) fn export(
        &self,
        paths: &[impl AsRef<str>],
        chunk_bytes: usize,
    ) -> Result<ExportStream> {
        let inside = paths
            .iter()
            .map(|path| self.inside(path.as_ref()).map(Path::to_owned))
            .collect::<Result<Vec<_>>>()?;
        let (sender, chunks) = sync_channel(1);
        let packer = self.pack_into(inside, SecondNames::Linked, chunk_bytes, sender)?;
        Ok((chunks, packer))
    }

    /// Walks the workspace for a quiesce against `parent`, recording its
    /// identities in `quiesces`, and starts packing what changed into `sender`
    /// as [`Workspace::export`] packs, but for a file's second names: each is
    /// packed as a file, since a save's reader takes no link. With a
    /// `tracker`, the walk reads only what it says was touched since
    /// `parent`'s walk. The answer it gives travels in a frame of
    /// `frame_bytes`.
    ///
    /// # Errors
    /// The walk could not read the workspace; nothing is packed or kept.
    pub(in crate::server) fn quiesce_walk(
        &self,
        quiesces: &Mutex<Quiesces>,
        tracker: Option<&dyn Tracker>,
        parent: Option<&str>,
        frame_bytes: usize,
        sender: SyncSender<Result<Vec<u8>>>,
    ) -> Result<(QuiesceWalk, std::thread::JoinHandle<()>)> {
        let mut quiesces = quiesces.lock().unwrap_or_else(PoisonError::into_inner);
        let walked = match tracker {
            Some(tracker) => quiesces.walk_tracked(&self.dir, parent, frame_bytes, tracker),
            None => quiesces.walk(&self.dir, parent, frame_bytes),
        }?;
        drop(quiesces);
        let packer = self.pack_into(
            walked.roots.clone(),
            SecondNames::Whole,
            transfer_chunk_bytes(frame_bytes),
            sender,
        )?;
        Ok((walked, packer))
    }

    /// Packs `inside`, paths already held inside the workspace, on a thread
    /// of its own into `sender`, at most `chunk_bytes` a chunk, a file's
    /// second names written as `names` says.
    fn pack_into(
        &self,
        inside: Vec<PathBuf>,
        names: SecondNames,
        chunk_bytes: usize,
        sender: SyncSender<Result<Vec<u8>>>,
    ) -> Result<std::thread::JoinHandle<()>> {
        let dir = self.dir.try_clone()?;
        let closed = Arc::clone(&self.closed);
        let handle = std::thread::Builder::new()
            .name(EXPORT_THREAD.to_owned())
            .spawn(move || {
                let mut writer = Chunks {
                    sender,
                    chunk_bytes,
                    buffer: Vec::with_capacity(chunk_bytes),
                    closed,
                };
                let borrowed = inside.iter().map(PathBuf::as_path).collect::<Vec<_>>();
                let packed = tree::pack(&dir, &borrowed, names, &mut writer)
                    .and_then(|()| io::Write::flush(&mut writer).map_err(Into::into));
                if let Err(failure) = packed {
                    // The reader may be gone; then nothing is owed.
                    let _unread = writer.sender.send(Err(failure));
                }
            })?;
        Ok(handle)
    }
}

/// The name of the thread that packs one export.
const EXPORT_THREAD: &str = "agent-export";

/// A writer that hands a tar stream on in chunks of at most `chunk_bytes`,
/// waiting while its reader has not taken the last one, and refusing once its
/// connection has ended: a pack writes each entry's header through it, so it
/// stops at the first one written after.
struct Chunks {
    sender: SyncSender<Result<Vec<u8>>>,
    chunk_bytes: usize,
    buffer: Vec<u8>,
    closed: Arc<AtomicBool>,
}

impl io::Write for Chunks {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        still_open(&self.closed)?;
        let room = self.chunk_bytes.saturating_sub(self.buffer.len());
        let taken = buf.len().min(room.max(1));
        self.buffer
            .extend_from_slice(buf.get(..taken).unwrap_or(buf));
        if self.buffer.len() >= self.chunk_bytes {
            self.flush()?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let full = std::mem::replace(&mut self.buffer, Vec::with_capacity(self.chunk_bytes));
        self.sender
            .send(Ok(full))
            .map_err(|_gone| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
