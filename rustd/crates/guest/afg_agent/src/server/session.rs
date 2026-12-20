//! One connection's calls: decoded, routed, answered.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures_util::StreamExt as _;
use jsonrpsee_types::error::{
    INVALID_REQUEST_CODE, METHOD_NOT_FOUND_CODE, OVERSIZED_REQUEST_CODE, PARSE_ERROR_CODE,
};
use jsonrpsee_types::{Id, Request};
use serde::Serialize;
use tokio::io::AsyncRead;
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinSet};
use tokio_util::codec::{AnyDelimiterCodec, AnyDelimiterCodecError, FramedRead};
use tokio_util::sync::CancellationToken;

use super::files::Workspace;
use super::launch::{InnerEnvironment, Placement};
use af_guest_wire::Ending;
use af_guest_wire::Sizes;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::{
    CountParams, Counted, DELIMITER, KillParams, METHOD_COUNT, METHOD_DELETE_FILE, METHOD_FREEZE,
    METHOD_HOSTS, METHOD_KILL, METHOD_LIST_DIR, METHOD_LIST_PROCESSES, METHOD_PROCESS_STATUS,
    METHOD_READ_FILE, METHOD_RECOVERY_IDLE, METHOD_RENEW, METHOD_SEARCH, METHOD_SPAWN, METHOD_SYNC,
    METHOD_THAW, METHOD_WRITE, METHOD_WRITE_FILE, PathParams, ProcessStatusParams, ReadParams,
    WriteFileParams, WriteParams,
};
use af_guest_wire::tree::{Quiesces, Tracker};

/// A line that is not JSON-RPC at all.
const DETAIL_UNREADABLE: &str = "the message is not a JSON-RPC request";
/// A line past the frame cap.
const DETAIL_OVERSIZED: &str = "the message is longer than the guest agent reads";
/// A method this guest agent does not serve.
const DETAIL_NO_METHOD: &str = "no such method";
/// A process's input closed; later writes are refused.
const EVENT_INPUT_CLOSED: &str = "agent_input_closed";

/// What a call on the blocking pool ends with: its answer's line, and the
/// transfer it finished, if any.
type Served = (Bytes, Option<u64>);

/// The state one connection owns.
pub(super) struct Session {
    workspace: Arc<Workspace>,
    /// Where every process the session starts is placed.
    placement: Arc<dyn Placement>,
    /// The environment every process it starts runs in, when it builds one.
    inner: Option<Arc<dyn InnerEnvironment>>,
    outbound: mpsc::UnboundedSender<Bytes>,
    /// Where each process's output and exit go, bounded.
    output: mpsc::Sender<Bytes>,
    processes: HashMap<u64, Running>,
    finished: BTreeMap<u64, Finished>,
    running: JoinSet<(u64, Ending)>,
    /// Calls on the blocking pool; each ends with its answer for the session
    /// to queue, and a transfer it finished for the session to forget.
    calls: JoinSet<Served>,
    next_process: u64,
    /// Trees crossing in chunks, by the number the client names them by.
    transfers: HashMap<u64, Transfer>,
    next_transfer: u64,
    /// Each save quiesce's identities; a new connection holds none.
    quiesces: Arc<Mutex<Quiesces>>,
    /// The record of what is touched between saves, when the guest keeps one.
    tracker: Option<Arc<dyn Tracker>>,
    /// Cancels the socket writer on read EOF so a stalled peer cannot wedge teardown.
    writer_stop: CancellationToken,
    /// The read clamp and the frame cap its starter chose.
    sizes: Sizes,
}

impl Session {
    /// A session answering through `outbound`, its processes placed by
    /// `placement`, run inside `inner` and speaking through `output`, its
    /// saves reading what `tracker` says was touched, its reads and lines
    /// held to `sizes`.
    pub(super) fn new(
        workspace: Arc<Workspace>,
        placement: Arc<dyn Placement>,
        inner: Option<Arc<dyn InnerEnvironment>>,
        tracker: Option<Arc<dyn Tracker>>,
        outbound: mpsc::UnboundedSender<Bytes>,
        output: mpsc::Sender<Bytes>,
        sizes: Sizes,
    ) -> Self {
        Self {
            workspace,
            placement,
            inner,
            outbound,
            output,
            processes: HashMap::new(),
            finished: BTreeMap::new(),
            running: JoinSet::new(),
            calls: JoinSet::new(),
            next_process: 0,
            transfers: HashMap::new(),
            next_transfer: 0,
            quiesces: Arc::default(),
            tracker,
            writer_stop: CancellationToken::new(),
            sizes,
        }
    }

    pub(super) fn with_writer_stop(mut self, writer_stop: CancellationToken) -> Self {
        self.writer_stop = writer_stop;
        self
    }

    /// Serves calls until the connection closes, then ends every call and
    /// every process.
    ///
    /// A line past the frame cap is answered, then ends the connection: the
    /// codec stops at the error, and a peer that sent one is not speaking the
    /// protocol.
    pub(super) async fn run(mut self, read: impl AsyncRead + Unpin) {
        let codec = AnyDelimiterCodec::new_with_max_length(
            vec![DELIMITER],
            vec![DELIMITER],
            self.sizes.max_frame_bytes,
        );
        let mut lines = FramedRead::new(read, codec);
        loop {
            tokio::select! {
                biased;
                Some(ended) = self.running.join_next(), if !self.running.is_empty() => {
                    if let Ok((process, ending)) = ended {
                        self.record_finished(process, ending);
                    }
                }
                Some(served) = self.calls.join_next(), if !self.calls.is_empty() => {
                    self.reaped(served);
                }
                frame = lines.next() => match frame {
                    Some(Ok(frame)) => self.dispatch(&frame),
                    Some(Err(AnyDelimiterCodecError::MaxChunkLengthExceeded)) => {
                        self.refuse(Id::Null, OVERSIZED_REQUEST_CODE, DETAIL_OVERSIZED);
                    }
                    Some(Err(AnyDelimiterCodecError::Io(_))) | None => break,
                },
            }
        }
        // A call on the blocking pool cannot be aborted, and the guest serves
        // its next connection only once this one's calls and exports have ended:
        // a search, pack or unpack stops at its next entry from here.
        self.workspace.close();
        // Cancel the writer so a stalled half-closed peer cannot block process
        // teardown in `lines.send().await`.
        self.writer_stop.cancel();
        // Drop transfer receivers and join any export threads before returning.
        self.close_transfers().await;
        // Every call has ended once this returns, a freeze among them, so
        // none freezes the leaf behind the thaw below.
        self.calls.shutdown().await;
        // Thawed before any process is told to stop: one held stopped
        // answers no TERM, and each would be waited out to its KILL.
        self.release_leaf().await;
        // Dropping every hold is what tells each process to stop.
        self.processes.clear();
        while self.running.join_next().await.is_some() {}
    }

    /// Decodes one line and routes it.
    fn dispatch(&mut self, frame: &[u8]) {
        match af_core::json::object_from_slice::<Request<'_>>(frame) {
            Ok(request) => self.route(&request),
            Err(failure) => {
                let code = if failure.is_syntax() || failure.is_eof() {
                    PARSE_ERROR_CODE
                } else {
                    INVALID_REQUEST_CODE
                };
                self.refuse(Id::Null, code, DETAIL_UNREADABLE);
            }
        }
    }

    /// Runs the call a request names.
    fn route(&mut self, request: &Request<'_>) {
        let id = request.id.clone().into_owned();
        match request.method.as_ref() {
            METHOD_RECOVERY_IDLE => self.recovery_idle(id, params(request)),
            METHOD_FREEZE => self.freeze(id, params(request)),
            METHOD_THAW => self.on_leaf(id, params(request), |leaf| leaf.thaw()),
            METHOD_SYNC => self.sync(id),
            METHOD_SPAWN => self.spawn(id, params(request)),
            METHOD_WRITE => {
                let written = params::<WriteParams>(request)
                    .and_then(|write| self.write(write.process_id, write.data));
                self.answer(id, written);
            }
            METHOD_KILL => {
                let killed =
                    params::<KillParams>(request).and_then(|kill| self.kill(kill.process_id));
                self.answer(id, killed);
            }
            METHOD_LIST_PROCESSES => {
                self.reap_finished();
                let listed = self.list_processes();
                self.answer(id, Ok(listed));
            }
            METHOD_PROCESS_STATUS => {
                self.reap_finished();
                let status = params::<ProcessStatusParams>(request)
                    .and_then(|query| self.process_status(query.process_id));
                self.answer(id, status);
            }
            METHOD_READ_FILE => {
                let most = self.sizes.max_read_bytes;
                self.on_files(
                    id,
                    params(request),
                    move |workspace, read: ReadParams<'static>| {
                        workspace.read(&read.path, read.max_bytes.min(most))
                    },
                );
            }
            METHOD_WRITE_FILE => self.on_files(
                id,
                params(request),
                |workspace, write: WriteFileParams<'static>| {
                    workspace.write(&write.path, &write.content)
                },
            ),
            METHOD_DELETE_FILE => self.on_files(
                id,
                params(request),
                |workspace, delete: PathParams<'static>| workspace.delete(&delete.path),
            ),
            METHOD_LIST_DIR => self.on_files(
                id,
                params(request),
                |workspace, list: PathParams<'static>| workspace.list(&list.path),
            ),
            METHOD_SEARCH => self.search(id, params(request)),
            METHOD_RENEW => self.renew(id, params(request)),
            METHOD_HOSTS => self.hosts(id, params(request)),
            METHOD_COUNT => {
                let counted =
                    params::<CountParams>(request).and_then(|params| match params.count {
                        Counted::PidsRefused => Ok(self.placement.pids_refused()?),
                    });
                self.answer(id, counted);
            }
            _other if self.transfer(id.clone(), request) => {}
            _unknown => self.refuse(id, METHOD_NOT_FOUND_CODE, DETAIL_NO_METHOD),
        }
    }

    /// Runs a file call on the blocking pool: the workspace handle blocks.
    fn on_files<P, T>(
        &mut self,
        id: Id<'static>,
        params: Result<P>,
        call: impl FnOnce(&Workspace, P) -> Result<T> + Send + 'static,
    ) where
        P: Send + 'static,
        T: Serialize + Clone + Send + 'static,
    {
        match params {
            Ok(params) => self.blocking(id, move |workspace| (call(workspace, params), None)),
            Err(failure) => self.answer::<T>(id, Err(failure)),
        }
    }

    /// Queues the answer of a call the blocking pool finished, and forgets
    /// the transfer it names. A panic aborts the process in the release
    /// profile, and PID 1 then powers the VM off, so only a build that
    /// unwinds reaches the `Err`: there the call answers nothing and names
    /// none, and its spool goes with the connection.
    ///
    /// A call is answered only here, once it is reaped: a caller that holds
    /// its answer finds that call running no longer, which an idle proof
    /// reads.
    fn reaped(&mut self, served: std::result::Result<Served, JoinError>) {
        if let Ok((answer, finished)) = served {
            post(&self.outbound, answer);
            self.forget(finished);
        }
    }

    /// Runs `call` on the blocking pool and answers with its result once it
    /// is reaped; the transfer it names, if any, is forgotten then.
    fn blocking<T>(
        &mut self,
        id: Id<'static>,
        call: impl FnOnce(&Workspace) -> (Result<T>, Option<u64>) + Send + 'static,
    ) where
        T: Serialize + Clone + Send + 'static,
    {
        let workspace = Arc::clone(&self.workspace);
        self.calls.spawn_blocking(move || {
            let (outcome, finished) = call(&workspace);
            (reply(id, outcome), finished)
        });
    }

    /// Queues a result or a refusal for `id`.
    fn answer<T: Serialize + Clone>(&self, id: Id<'static>, outcome: Result<T>) {
        post(&self.outbound, reply(id, outcome));
    }

    /// Queues a protocol refusal that no call produced.
    fn refuse(&self, id: Id<'static>, code: i32, detail: &'static str) {
        let event = EVENT_CALL_REFUSED;
        tracing::debug!(event, code, detail, "the guest agent refused a message");
        post(&self.outbound, refusal(id, code, detail));
    }
}

#[cfg(test)]
#[path = "end_tests.rs"]
mod end_tests;
#[path = "session_leaf.rs"]
mod leaf;
#[path = "session_process.rs"]
mod process;
#[cfg(test)]
#[path = "recovery_tests.rs"]
mod recovery_tests;
#[path = "session_renew.rs"]
mod renew;
#[path = "session_search.rs"]
mod search;
#[path = "session_transfer.rs"]
mod transfer;
#[path = "session_transfer_state.rs"]
mod transfer_state;
#[path = "session_wire.rs"]
mod wire;

use self::process::{Finished, Running};
use self::transfer_state::Transfer;
use self::wire::{EVENT_CALL_REFUSED, params, post, refusal, reply};
