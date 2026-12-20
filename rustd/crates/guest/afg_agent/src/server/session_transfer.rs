//! Trees crossing in frames: each streaming import unpacks straight into the
//! workspace with zero intermediate archive file, and each export packs as it
//! is read on the blocking pool. A save's quiesce walk is an export of what
//! changed since the last committed quiesce.

use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};

use jsonrpsee_types::{Id, Request};

use super::Session;
use super::params;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{
    ExportChunk, ExportOpenParams, ExportReadParams, ImportStreamParams, METHOD_EXPORT_OPEN,
    METHOD_EXPORT_READ, METHOD_IMPORT_STREAM, METHOD_QUIESCE_RELEASE, METHOD_QUIESCE_WALK,
    METHOD_TRANSFER_DROP, QuiesceReleaseParams, QuiesceWalkParams, QuiesceWalked, TransferOpened,
    TransferParams, transfer_chunk_bytes,
};
use af_guest_wire::tree::{QuiesceWalk, StreamUnpacker, Whole};

/// A transfer the session does not hold: never opened, finished, or given up.
const DETAIL_NO_TRANSFER: &str = "no transfer with that identifier";
/// An export read that does not start where the last one ended.
const DETAIL_OUT_OF_ORDER: &str = "an export is read in order, from where the last read ended";
/// A save's walk read only the entries touched since the last committed one.
const EVENT_QUIESCE_TRACKED: &str = "agent_quiesce_tracked";
/// A save's walk read every entry, for the reason the record names.
const EVENT_QUIESCE_WALKED_WHOLE: &str = "agent_quiesce_walked_whole";

/// One tree crossing, held until it is committed, read to its end or given
/// up, or the connection closes.
pub(super) enum Transfer {
    /// A direct streaming import unpacking straight into the workspace.
    ImportStream {
        stream: Arc<Mutex<Option<StreamUnpacker>>>,
    },
    /// A tar stream being packed, read in order.
    Export { stream: Arc<Mutex<Exporting>> },
}

/// An export's chunks as the packer hands them over, and how far they have
/// been read.
pub(super) struct Exporting {
    chunks: Option<Receiver<Result<Vec<u8>>>>,
    offset: u64,
    packer: Option<std::thread::JoinHandle<()>>,
}

impl Exporting {
    fn new(chunks: Receiver<Result<Vec<u8>>>, packer: Option<std::thread::JoinHandle<()>>) -> Self {
        Self {
            chunks: Some(chunks),
            offset: 0,
            packer,
        }
    }

    fn take_close(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.chunks = None;
        self.packer.take()
    }
}

impl Session {
    /// Runs the transfer call `request` names; `false` when it names none.
    pub(super) fn transfer(&mut self, id: Id<'static>, request: &Request<'_>) -> bool {
        match request.method.as_ref() {
            METHOD_IMPORT_STREAM => self.import_stream(id, params(request)),
            METHOD_EXPORT_OPEN => self.open_export(id, params(request)),
            METHOD_EXPORT_READ => self.read_export(id, params(request)),
            METHOD_QUIESCE_WALK => self.quiesce_walk(id, params(request)),
            METHOD_QUIESCE_RELEASE => self.quiesce_release(id, params(request)),
            METHOD_TRANSFER_DROP => self.drop_transfer(id, params(request)),
            _other => return false,
        }
        true
    }

    /// Forgets the transfer a call on the blocking pool finished, if any.
    pub(super) fn forget(&mut self, finished: Option<u64>) {
        if let Some(transfer) = finished {
            self.transfers.remove(&transfer);
        }
    }

    /// Whether any export packer stream is still open in this session.
    pub(super) fn has_active_exports(&self) -> bool {
        self.transfers
            .values()
            .any(|transfer| matches!(transfer, Transfer::Export { .. }))
    }

    /// Closes every active transfer and joins any export packer threads before teardown.
    pub(super) async fn close_transfers(&mut self) {
        let mut handles = Vec::new();
        for (_id, transfer) in std::mem::take(&mut self.transfers) {
            match transfer {
                Transfer::ImportStream { stream } => {
                    let unpacker = stream.lock().unwrap_or_else(PoisonError::into_inner).take();
                    if let Some(unpacker) = unpacker {
                        let _aborted = tokio::task::spawn_blocking(move || unpacker.abort()).await;
                    }
                }
                Transfer::Export { stream } => {
                    let handle = stream
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take_close();
                    if let Some(handle) = handle {
                        handles.push(handle);
                    }
                }
            }
        }
        if !handles.is_empty() {
            let _joined = tokio::task::spawn_blocking(move || {
                for handle in handles {
                    let _joined = handle.join();
                }
            })
            .await;
        }
    }

    /// The next transfer number, holding `transfer` under it.
    fn hold(&mut self, transfer: Transfer) -> u64 {
        let transfer_id = self.next_transfer;
        self.next_transfer += 1;
        self.transfers.insert(transfer_id, transfer);
        transfer_id
    }

    /// Drops an active transfer, cleaning up partial writes on a streaming import.
    fn drop_transfer(&mut self, id: Id<'static>, params: Result<TransferParams>) {
        match params.and_then(|forget| {
            self.transfers
                .remove(&forget.transfer_id)
                .ok_or_else(no_transfer)
        }) {
            Ok(Transfer::ImportStream { stream }) => self.blocking(id, move |_workspace| {
                let unpacker = stream.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(unpacker) = unpacker {
                    unpacker.abort();
                }
                (Ok(()), None)
            }),
            Ok(Transfer::Export { stream }) => {
                let handle = stream
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take_close();
                if let Some(handle) = handle {
                    drop(tokio::task::spawn_blocking(move || {
                        let _joined = handle.join();
                    }));
                }
                self.answer(id, Ok(()));
            }
            Err(failure) => self.answer::<()>(id, Err(failure)),
        }
    }

    /// Routes one `fs/import_stream` frame on the blocking pool.
    fn import_stream(&mut self, id: Id<'static>, frame: Result<ImportStreamParams<'static>>) {
        let frame = match frame {
            Ok(frame) => frame,
            Err(failure) => return self.answer::<()>(id, Err(failure)),
        };
        match frame {
            ImportStreamParams::Open { at, clean_target } => {
                let at = match self.workspace.import_root(&at) {
                    Ok(at) => at,
                    Err(failure) => return self.answer::<TransferOpened>(id, Err(failure)),
                };
                let slot = Arc::new(Mutex::new(None));
                let transfer_id = self.hold(Transfer::ImportStream {
                    stream: Arc::clone(&slot),
                });
                self.blocking(id, move |workspace| {
                    match workspace.open_import_stream(&at, clean_target) {
                        Ok(unpacker) => {
                            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(unpacker);
                            (Ok(TransferOpened { transfer_id }), None)
                        }
                        Err(failure) => (Err(failure), Some(transfer_id)),
                    }
                });
            }
            ImportStreamParams::Entry {
                transfer_id,
                path,
                mode,
                entry,
            } => self.on_import_stream(id, transfer_id, move |unpacker| {
                unpacker.entry(&path, mode, entry)
            }),
            ImportStreamParams::Chunk { transfer_id, data } => {
                self.on_import_stream(id, transfer_id, move |unpacker| unpacker.chunk(&data));
            }
            ImportStreamParams::Hole { transfer_id, bytes } => {
                self.on_import_stream(id, transfer_id, move |unpacker| unpacker.hole(bytes));
            }
            ImportStreamParams::Commit { transfer_id } => {
                self.finish_import_stream(id, transfer_id, true);
            }
            ImportStreamParams::Abort { transfer_id } => {
                self.finish_import_stream(id, transfer_id, false);
            }
        }
    }

    /// Applies one incremental step to an active streaming import; any error
    /// cleans up and forgets the transfer immediately.
    fn on_import_stream(
        &mut self,
        id: Id<'static>,
        transfer_id: u64,
        step: impl FnOnce(&mut StreamUnpacker) -> Result<()> + Send + 'static,
    ) {
        let stream = match self.import_stream_handle(transfer_id) {
            Ok(stream) => stream,
            Err(failure) => return self.answer::<()>(id, Err(failure)),
        };
        self.blocking(id, move |_workspace| {
            let mut guard = stream.lock().unwrap_or_else(PoisonError::into_inner);
            let outcome = guard.as_mut().map_or_else(|| Err(no_transfer()), step);
            if outcome.is_err() {
                drop(guard.take());
                return (outcome, Some(transfer_id));
            }
            (Ok(()), None)
        });
    }

    /// Commits or aborts an active streaming import, forgetting it either way.
    fn finish_import_stream(&mut self, id: Id<'static>, transfer_id: u64, commit: bool) {
        let taken = match self.transfers.remove(&transfer_id) {
            Some(Transfer::ImportStream { stream }) => Ok(stream),
            Some(other) => {
                self.transfers.insert(transfer_id, other);
                Err(no_transfer())
            }
            None => Err(no_transfer()),
        };
        match taken {
            Ok(stream) if commit => self.blocking(id, move |_workspace| {
                let unpacker = stream.lock().unwrap_or_else(PoisonError::into_inner).take();
                let outcome = unpacker.map_or_else(|| Err(no_transfer()), StreamUnpacker::commit);
                (outcome, None)
            }),
            Ok(stream) => self.blocking(id, move |_workspace| {
                let unpacker = stream.lock().unwrap_or_else(PoisonError::into_inner).take();
                let outcome = unpacker.map_or_else(
                    || Err(no_transfer()),
                    |u| {
                        u.abort();
                        Ok(())
                    },
                );
                (outcome, None)
            }),
            Err(failure) => self.answer::<()>(id, Err(failure)),
        }
    }

    /// Starts packing an export, answered with its number at once; the pack
    /// runs only as far ahead as its reader.
    fn open_export(&mut self, id: Id<'static>, params: Result<ExportOpenParams<'static>>) {
        let most = transfer_chunk_bytes(self.sizes.max_frame_bytes);
        let opened = params.and_then(|open| self.workspace.export(&open.paths, most));
        let answered = opened.map(|(chunks, packer)| {
            let stream = Arc::new(Mutex::new(Exporting::new(chunks, Some(packer))));
            TransferOpened {
                transfer_id: self.hold(Transfer::Export { stream }),
            }
        });
        self.answer(id, answered);
    }

    /// Reads the next chunk of an export, which must start where the last
    /// one ended; the chunk that ends it, or a failure, forgets it.
    fn read_export(&mut self, id: Id<'static>, params: Result<ExportReadParams>) {
        let found = params.and_then(|read| match self.transfers.get(&read.transfer_id) {
            Some(Transfer::Export { stream }) => Ok((Arc::clone(stream), read)),
            Some(Transfer::ImportStream { .. }) | None => Err(no_transfer()),
        });
        match found {
            Ok((stream, read)) => self.blocking(id, move |_workspace| {
                let mut stream = stream.lock().unwrap_or_else(PoisonError::into_inner);
                let next = if read.offset == stream.offset {
                    stream.chunks.as_ref().map_or_else(
                        || Ok(Vec::new()),
                        |rx| rx.recv().unwrap_or_else(|_| Ok(Vec::new())),
                    )
                } else {
                    Err(error::invalid_params(DETAIL_OUT_OF_ORDER))
                };
                match next {
                    Ok(data) => {
                        let end = data.is_empty();
                        stream.offset = stream
                            .offset
                            .saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
                        let chunk = ExportChunk {
                            data: data.into(),
                            end,
                        };
                        (Ok(chunk), end.then_some(read.transfer_id))
                    }
                    Err(failure) => (Err(failure), Some(read.transfer_id)),
                }
            }),
            Err(failure) => self.answer::<ExportChunk>(id, Err(failure)),
        }
    }

    /// Walks the workspace for a save's quiesce and holds the export of what
    /// changed under a number of its own, answered with the walk; the export
    /// is read as `fs/export_read` reads one. The walk runs on the blocking
    /// pool; one that fails forgets its export.
    fn quiesce_walk(&mut self, id: Id<'static>, params: Result<QuiesceWalkParams>) {
        let walk = match params {
            Ok(walk) => walk,
            Err(failure) => return self.answer::<QuiesceWalked>(id, Err(failure)),
        };
        let (sender, chunks) = sync_channel(1);
        let stream = Arc::new(Mutex::new(Exporting::new(chunks, None)));
        let transfer_id = self.hold(Transfer::Export {
            stream: Arc::clone(&stream),
        });
        let (quiesces, frame_bytes) = (Arc::clone(&self.quiesces), self.sizes.max_frame_bytes);
        let tracker = self.tracker.clone();
        self.blocking(id, move |workspace| {
            let parent = walk.parent.as_deref();
            let walked =
                workspace.quiesce_walk(&quiesces, tracker.as_deref(), parent, frame_bytes, sender);
            match walked {
                Ok((walked, packer)) => {
                    stream.lock().unwrap_or_else(PoisonError::into_inner).packer = Some(packer);
                    said(&walked);
                    (Ok(answered(walked, transfer_id)), None)
                }
                Err(failure) => (Err(failure), Some(transfer_id)),
            }
        });
    }

    /// Ends a quiesce, keeping its identities when it names the generation the
    /// daemon committed from it.
    fn quiesce_release(&mut self, id: Id<'static>, params: Result<QuiesceReleaseParams>) {
        let quiesces = Arc::clone(&self.quiesces);
        self.on_files(
            id,
            params,
            move |_workspace, release: QuiesceReleaseParams| {
                quiesces
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .release(release.quiesce, release.generation.as_deref())
            },
        );
    }

    /// The streaming unpacker of import `transfer_id`.
    fn import_stream_handle(&self, transfer_id: u64) -> Result<Arc<Mutex<Option<StreamUnpacker>>>> {
        match self.transfers.get(&transfer_id) {
            Some(Transfer::ImportStream { stream }) => Ok(Arc::clone(stream)),
            Some(Transfer::Export { .. }) | None => Err(no_transfer()),
        }
    }
}

/// Logs how a save's walk read the workspace: only what was touched since
/// the last committed one, or every entry and why.
fn said(walked: &QuiesceWalk) {
    let (entries, changed_bytes) = (walked.entries, walked.changed_bytes);
    match walked.whole.map(Whole::as_str) {
        None => {
            let event = EVENT_QUIESCE_TRACKED;
            tracing::info!(event, entries, changed_bytes);
        }
        Some(reason) => {
            let event = EVENT_QUIESCE_WALKED_WHOLE;
            tracing::info!(event, reason, entries, changed_bytes);
        }
    }
}

/// A quiesce's walk as its answer names it, its export held as `transfer_id`.
fn answered(walked: QuiesceWalk, transfer_id: u64) -> QuiesceWalked {
    QuiesceWalked {
        quiesce: walked.quiesce,
        transfer_id,
        delta: walked.delta,
        removed: walked.removed,
        entries: walked.entries,
        changed_bytes: walked.changed_bytes,
    }
}

/// The refusal for a transfer the session does not hold.
fn no_transfer() -> error::Error {
    error::invalid_params(DETAIL_NO_TRANSFER)
}

#[cfg(test)]
#[path = "transfer_tests.rs"]
mod tests;
