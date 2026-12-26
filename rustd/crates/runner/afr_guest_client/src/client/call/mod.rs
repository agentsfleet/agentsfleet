//! A call on its way to the guest agent, and the kill a process's events send
//! when their reader leaves before the process ended.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use serde_json::value::RawValue;
use tokio::sync::{mpsc, oneshot};

use crate::api::{Process, ProcessId};
use af_guest_wire::error::{Error, Result};
use af_guest_wire::protocol::{KillParams, METHOD_KILL, request};

/// The number each call carries, so its answer finds its way back. Shared by
/// every caller and by the link, which sends a kill of its own.
#[derive(Debug, Default)]
pub(super) struct CallIds(AtomicU64);

impl CallIds {
    /// The next unused number.
    pub(super) fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

/// One call on its way to the guest agent, already a line.
pub(super) struct Call {
    /// The number its answer carries.
    pub(super) id: u64,
    /// The request, delimited and ready to write.
    pub(super) line: Bytes,
    /// Where its answer goes.
    pub(super) reply: Reply,
}

/// Where an answer goes, and what it becomes on the way.
pub(super) enum Reply {
    /// The raw result, for the caller to decode.
    Value(oneshot::Sender<Result<Box<RawValue>>>),
    /// A started process, registered for its events before the caller sees it.
    Process(oneshot::Sender<Result<Process>>),
}

impl Reply {
    /// Answers with a failure.
    pub(super) fn fail(self, failure: Error) {
        let _caller_gone = match self {
            Self::Value(sender) => sender.send(Err(failure)).is_ok(),
            Self::Process(sender) => sender.send(Err(failure)).is_ok(),
        };
    }
}

/// The kill that ends `process`, numbered from `ids`; its answer is heard by
/// no one.
pub(super) fn kill(ids: &CallIds, process: ProcessId) -> Option<Call> {
    let id = ids.next();
    let params = KillParams {
        process_id: process.get(),
    };
    let (reply, _unheard) = oneshot::channel();
    // A struct of one integer always encodes.
    request(id, METHOD_KILL, &params).ok().map(|line| Call {
        id,
        line,
        reply: Reply::Value(reply),
    })
}

/// What `process`'s events run when their reader leaves before it ended — a
/// tool call cancelled mid-command — so the command does not run on, unread,
/// to its timeout in a workspace someone else now works in.
///
/// Fire and forget, by design: it runs in a drop, where nothing can wait and
/// no caller hears a failure. `kills` is weak, so a process kept open never
/// keeps its connection open; once the client is gone it sends nothing, since
/// closing the connection ends every process. The priority unbounded channel
/// guarantees a saturated normal call backlog never drops a kill.
pub(super) fn kill_on_abandon(
    kills: mpsc::WeakUnboundedSender<Call>,
    ids: Arc<CallIds>,
    process: ProcessId,
) -> impl FnOnce() + Send + Sync + 'static {
    move || {
        let Some(kills) = kills.upgrade() else {
            return;
        };
        if let Some(call) = kill(&ids, process) {
            drop(kills.send(call));
        }
    }
}

#[cfg(test)]
mod tests;
