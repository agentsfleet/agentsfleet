//! The task that owns one guest agent stream.

use std::borrow::Cow;
use std::collections::{HashMap, hash_map::Entry};
use std::sync::Arc;

use af_core::error_code;
use futures_util::StreamExt as _;
use jsonrpsee_types::{ErrorObject, Id};
use serde::Deserialize;
use serde::de::Error as _;
use serde_json::value::RawValue;
use tokio::io::{AsyncWriteExt as _, ReadHalf, WriteHalf};
use tokio::sync::mpsc;
use tokio_util::codec::{AnyDelimiterCodec, FramedRead};
use tokio_util::sync::CancellationToken;

use super::{call, call::Call, call::CallIds, call::Reply};
use crate::api::{Process, ProcessId};
use crate::events::{Events, Feed};
use af_guest_wire::AgentStream;
use af_guest_wire::Ending;
use af_guest_wire::Sizes;
use af_guest_wire::error::{self, Result};
use af_guest_wire::protocol::{
    DELIMITER, ExitedParams, NOTIFY_EXITED, NOTIFY_OUTPUT, OutputParams, READ_CHUNK_BYTES,
    SpawnResult, decoded,
};

/// How many calls may wait for the link to send them.
const CALL_BACKLOG: usize = 64;
/// The link took its stream.
const EVENT_LINK_STARTED: &str = "agent_link_started";
/// The connection closed with nothing open.
const EVENT_LINK_COMPLETED: &str = "agent_link_completed";
/// The connection closed, or was given up, with calls or processes open.
const EVENT_LINK_FAILED: &str = "agent_link_failed";
/// A message from the guest agent did not decode.
const EVENT_MESSAGE_UNREADABLE: &str = "agent_message_unreadable";
/// A chunk of output longer than one read, which no guest agent sends: dropped,
/// since a view of it would pin the whole allocation.
const EVENT_OUTPUT_OVERSIZED: &str = "agent_output_oversized";
/// What a message that is neither a notification nor an answer lacks.
const FIELD_METHOD_OR_ID: &str = "method or id";

/// Starts a link task over `stream`, numbering its own calls from `ids`.
pub(super) fn start(stream: Box<dyn AgentStream>, ids: &Arc<CallIds>, sizes: Sizes) -> Linked {
    let (calls, queue) = mpsc::channel(CALL_BACKLOG);
    let lost = CancellationToken::new();
    let outbox = calls.downgrade();
    let link = Link::new(stream, queue, outbox, Arc::clone(ids), lost.clone(), sizes);
    tokio::spawn(link.run());
    Linked { calls, lost }
}

/// One link's ends the client keeps: where calls go, and the token that
/// marks it lost.
#[derive(Debug, Clone)]
pub(super) struct Linked {
    pub(super) calls: mpsc::Sender<Call>,
    pub(super) lost: CancellationToken,
}

impl Linked {
    /// Whether calls can still go over it.
    pub(super) fn is_open(&self) -> bool {
        !self.lost.is_cancelled() && !self.calls.is_closed()
    }
}

/// Either message the guest agent sends, read in one pass: a notification names
/// a method, an answer names the call it answers and carries a result or an
/// error. Trying one envelope and then the other would scan every answer twice.
#[derive(Deserialize)]
struct Incoming<'a> {
    #[serde(borrow, default)]
    method: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    params: Option<&'a RawValue>,
    #[serde(borrow, default)]
    id: Option<Id<'a>>,
    #[serde(borrow, default)]
    result: Option<&'a RawValue>,
    #[serde(borrow, default)]
    error: Option<ErrorObject<'a>>,
}

/// The stream and everything waiting on it.
pub(super) struct Link {
    lines: FramedRead<ReadHalf<Box<dyn AgentStream>>, AnyDelimiterCodec>,
    write: WriteHalf<Box<dyn AgentStream>>,
    calls: mpsc::Receiver<Call>,
    /// Where a process's events queue their kill when their reader leaves;
    /// weak, so a process kept open never keeps the connection open.
    outbox: mpsc::WeakSender<Call>,
    ids: Arc<CallIds>,
    lost: CancellationToken,
    pending: HashMap<u64, Reply>,
    processes: HashMap<ProcessId, Feed>,
    /// What each process's events keep unread at each edge.
    edge_bytes: usize,
    /// Whether a chunk past one read was warned about: the first is worth a
    /// warning, the rest a debug line, so a hostile sandbox cannot flood the
    /// journal.
    oversized_warned: bool,
}

impl Link {
    /// A link over `stream`, taking calls from `calls`, whose weak sender
    /// `outbox` each process's events queue their kill on, given up when
    /// `lost` is cancelled, reading lines and keeping output as `sizes` says.
    pub(super) fn new(
        stream: Box<dyn AgentStream>,
        calls: mpsc::Receiver<Call>,
        outbox: mpsc::WeakSender<Call>,
        ids: Arc<CallIds>,
        lost: CancellationToken,
        sizes: Sizes,
    ) -> Self {
        let (read, write) = tokio::io::split(stream);
        let codec = AnyDelimiterCodec::new_with_max_length(
            vec![DELIMITER],
            vec![DELIMITER],
            sizes.max_frame_bytes,
        );
        Self {
            lines: FramedRead::new(read, codec),
            write,
            calls,
            outbox,
            ids,
            lost,
            pending: HashMap::new(),
            processes: HashMap::new(),
            edge_bytes: sizes.edge_bytes,
            oversized_warned: false,
        }
    }

    /// Sends calls and routes answers until the stream or the client closes,
    /// or a call's deadline gives the link up. The link is marked lost before
    /// anything waiting on it is failed, so a call that hears the failure
    /// finds the link closed and dials another.
    pub(super) async fn run(mut self) {
        let event = EVENT_LINK_STARTED;
        tracing::debug!(event, "the guest agent connection opened");
        let lost = self.lost.clone();
        loop {
            let open = tokio::select! {
                biased;
                () = lost.cancelled() => false,
                open = self.next(&lost) => open,
            };
            if !open {
                break;
            }
        }
        lost.cancel();
        self.interrupt();
    }

    /// Keep requests and responses fair while the outer wait prioritizes loss.
    async fn next(&mut self, lost: &CancellationToken) -> bool {
        tokio::select! {
            call = self.calls.recv() => match call {
                Some(call) => self.send_unless_lost(call, lost).await,
                None => false,
            },
            frame = self.lines.next() => match frame {
                Some(Ok(frame)) => match self.receive(&frame).and_then(|orphan| self.abandon(orphan)) {
                    Some(kill) => self.send_unless_lost(kill, lost).await,
                    None => true,
                },
                Some(Err(_)) | None => false,
            },
        }
    }

    /// Sends one call, unless the link is given up first: a stopped guest agent
    /// stops reading, and a send into a full socket would wait forever.
    async fn send_unless_lost(&mut self, call: Call, lost: &CancellationToken) -> bool {
        self.pending.insert(call.id, call.reply);
        tokio::select! {
            biased;
            () = lost.cancelled() => false,
            sent = self.write.write_all(&call.line) => sent.is_ok(),
        }
    }

    /// Routes one message: a notification or an answer. Answers with a
    /// process whose caller left before it started, which the guest agent must
    /// end.
    fn receive(&mut self, frame: &[u8]) -> Option<ProcessId> {
        let routed = af_core::json::object_from_slice::<Incoming<'_>>(frame).and_then(|incoming| {
            match (incoming.method, incoming.id) {
                (Some(method), _) => self.notified(&method, incoming.params).map(|()| None),
                (None, Some(id)) => {
                    let outcome = match incoming.error {
                        Some(refusal) => Err(error::refused(refusal.code(), refusal.message())),
                        None => Ok(incoming.result.unwrap_or(RawValue::NULL).to_owned()),
                    };
                    Ok(self.answered(&id, outcome))
                }
                (None, None) => Err(serde_json::Error::missing_field(FIELD_METHOD_OR_ID)),
            }
        });
        routed.unwrap_or_else(|failure| {
            unreadable(&failure);
            None
        })
    }

    /// Hands an answer to the call that waits for it; a started process no
    /// one is waiting for comes back to be ended.
    fn answered(&mut self, id: &Id<'_>, outcome: Result<Box<RawValue>>) -> Option<ProcessId> {
        match id.as_number().and_then(|id| self.pending.remove(id)) {
            Some(Reply::Value(sender)) => {
                let _caller_gone = sender.send(outcome);
                None
            }
            Some(Reply::Process(sender)) => {
                let registered = outcome.and_then(|raw| self.register(&raw));
                sender
                    .send(registered)
                    .err()
                    .and_then(Result::ok)
                    .map(|unclaimed| {
                        self.processes.remove(&unclaimed.id);
                        unclaimed.id
                    })
            }
            None => None,
        }
    }

    /// Opens the events of a process the guest agent just started, which kill
    /// it when they go before it ended.
    fn register(&mut self, raw: &RawValue) -> Result<Process> {
        let started: SpawnResult = decoded(raw)?;
        let id = ProcessId::new(started.process_id);
        let Entry::Vacant(slot) = self.processes.entry(id) else {
            return Err(error::refused(
                jsonrpsee_types::error::INTERNAL_ERROR_CODE,
                "guest agent returned a duplicate live process_id",
            ));
        };
        let (feed, mut events) = Events::keeping(self.edge_bytes);
        events.on_connection(self.lost.clone());
        let ids = Arc::clone(&self.ids);
        events.on_abandon(call::kill_on_abandon(self.outbox.clone(), ids, id));
        slot.insert(feed);
        Ok(Process { id, events })
    }

    /// Delivers a process's output or its end, never waiting on its reader.
    fn notified(&mut self, method: &str, params: Option<&RawValue>) -> serde_json::Result<()> {
        let params = params.unwrap_or(RawValue::NULL);
        match method {
            NOTIFY_OUTPUT => {
                let output: OutputParams = decoded(params)?;
                if output.data.len() > READ_CHUNK_BYTES {
                    self.oversized(output.process_id, output.data.len());
                } else if let Some(feed) = self.processes.get(&ProcessId::new(output.process_id)) {
                    feed.output(output.stream, output.data);
                } else {
                    // A process the link no longer tracks: its output has no reader.
                }
            }
            NOTIFY_EXITED => {
                let exited: ExitedParams = decoded(params)?;
                if let Some(feed) = self.processes.remove(&ProcessId::new(exited.process_id)) {
                    feed.end(exited.ending, exited.output_abandoned);
                }
            }
            _unknown => {}
        }
        Ok(())
    }

    /// Logs a chunk of output longer than one read, dropped unread: the first
    /// at warn, the rest at debug.
    fn oversized(&mut self, process: u64, bytes: usize) {
        let event = EVENT_OUTPUT_OVERSIZED;
        if std::mem::replace(&mut self.oversized_warned, true) {
            {
                let (process_id, message) = (&process, format_args!("another oversized chunk"));
                tracing::debug!(message, event, process_id, bytes);
            };
        } else {
            let error_code = error_code::INTERNAL_OPERATION_FAILED.as_str();
            {
                let (process_id, message) = (
                    &process,
                    format_args!("a chunk of output is longer than one read"),
                );
                tracing::warn!(message, event, error_code, process_id, bytes);
            };
        }
    }

    /// The kill that ends a process no caller is waiting for; its answer is
    /// heard by no one.
    fn abandon(&self, process: ProcessId) -> Option<Call> {
        call::kill(&self.ids, process)
    }

    /// Fails every waiting call and ends every open process, once each.
    fn interrupt(self) {
        let calls = self.pending.len();
        let processes = self.processes.len();
        self.pending
            .into_values()
            .for_each(|reply| reply.fail(error::connection_lost()));
        for feed in self.processes.into_values() {
            feed.end(Ending::Interrupted, false);
        }
        if calls + processes == 0 {
            let event = EVENT_LINK_COMPLETED;
            tracing::debug!(event, "the guest agent connection closed");
        } else {
            let event = EVENT_LINK_FAILED;
            let error_code = error_code::INTERNAL_OPERATION_FAILED.as_str();
            {
                let (message,) = (format_args!(
                    "the guest agent connection closed under open work"
                ),);
                tracing::warn!(message, event, error_code, calls, processes);
            };
        }
    }
}

/// Logs a message that did not decode: where it failed, never the decoder's
/// sentence, which can quote the value it refused — and the guest agent shares
/// its sandbox with tenant code.
fn unreadable(failure: &serde_json::Error) {
    let event = EVENT_MESSAGE_UNREADABLE;
    let error_code = error_code::INTERNAL_OPERATION_FAILED.as_str();
    let (line, column) = (failure.line(), failure.column());
    {
        let message = format_args!("a message from the guest agent did not decode");
        tracing::warn!(message, event, error_code, line, column);
    };
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
