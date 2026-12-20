//! Transfer state, capacity guards, export thread tracking, and wire helpers.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};

use super::Session;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::QuiesceWalked;
use af_guest_wire::tree::{QuiesceWalk, StreamUnpacker, Whole};

/// A transfer the session does not hold: never opened, finished, or given up.
const DETAIL_NO_TRANSFER: &str = "no transfer with that identifier";
/// Maximum concurrent active transfers per connection so an OOM-exempt agent
/// cannot allocate unbounded export buffers or OS threads.
const MAX_TRANSFERS: usize = 32;
/// Refusal when too many transfers are already open on one connection.
const DETAIL_TOO_MANY_TRANSFERS: &str = "too many concurrent transfers open";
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
    pub(super) chunks: Option<Receiver<Result<Vec<u8>>>>,
    pub(super) packer: Option<std::thread::JoinHandle<()>>,
    pub(super) offset: u64,
}

impl Exporting {
    pub(super) fn new(
        chunks: Receiver<Result<Vec<u8>>>,
        packer: Option<std::thread::JoinHandle<()>>,
    ) -> Self {
        Self {
            chunks: Some(chunks),
            packer,
            offset: 0,
        }
    }

    pub(super) fn take_close(&mut self) -> Option<std::thread::JoinHandle<()>> {
        // Drop the receiver first so a packer blocked on `sync_channel::send`
        // wakes immediately with `BrokenPipe`.
        drop(self.chunks.take());
        self.packer.take()
    }
}

impl Session {
    /// Forgets the transfer a call on the blocking pool finished, if any.
    pub(super) fn forget(&mut self, finished: Option<u64>) {
        if let Some(Transfer::Export { stream }) =
            finished.and_then(|id| self.transfers.remove(&id))
        {
            let packer = stream
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take_close();
            if let Some(packer) = packer {
                drop(tokio::task::spawn_blocking(move || {
                    let _joined = packer.join();
                }));
            }
        }
    }

    /// Whether any active export packer thread is still open on this session.
    pub(super) fn has_active_exports(&self) -> bool {
        self.transfers.values().any(|transfer| match transfer {
            Transfer::ImportStream { .. } => false,
            Transfer::Export { stream } => stream
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .packer
                .as_ref()
                .is_some_and(|handle| !handle.is_finished()),
        })
    }

    /// Drops every active transfer's receiver and joins any export packer
    /// threads before `Session::run` returns so zero workspace FDs leak.
    pub(super) async fn close_transfers(&mut self) {
        let mut packers = Vec::new();
        for transfer in std::mem::take(&mut self.transfers).into_values() {
            if let Transfer::Export { stream } = transfer {
                let handle = stream
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take_close();
                if let Some(handle) = handle {
                    packers.push(handle);
                }
            }
        }
        if !packers.is_empty() {
            let _joined = tokio::task::spawn_blocking(move || {
                for handle in packers {
                    let _done = handle.join();
                }
            })
            .await;
        }
    }

    /// The next transfer number, holding `transfer` under it.
    pub(super) fn hold(&mut self, transfer: Transfer) -> u64 {
        let transfer_id = self.next_transfer;
        self.next_transfer += 1;
        self.transfers.insert(transfer_id, transfer);
        transfer_id
    }

    pub(super) fn check_transfer_capacity(&self) -> Result<()> {
        if self.transfers.len() >= MAX_TRANSFERS {
            return Err(error::invalid_params(DETAIL_TOO_MANY_TRANSFERS));
        }
        Ok(())
    }

    /// The streaming unpacker of import `transfer_id`.
    pub(super) fn import_stream_handle(
        &self,
        transfer_id: u64,
    ) -> Result<Arc<Mutex<Option<StreamUnpacker>>>> {
        match self.transfers.get(&transfer_id) {
            Some(Transfer::ImportStream { stream }) => Ok(Arc::clone(stream)),
            Some(Transfer::Export { .. }) | None => Err(no_transfer()),
        }
    }
}

/// Logs how a save's walk read the workspace: only what was touched since
/// the last committed one, or every entry and why.
pub(super) fn said(walked: &QuiesceWalk) {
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
pub(super) fn answered(walked: QuiesceWalk, transfer_id: u64) -> QuiesceWalked {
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
pub(super) fn no_transfer() -> error::Error {
    error::invalid_params(DETAIL_NO_TRANSFER)
}
