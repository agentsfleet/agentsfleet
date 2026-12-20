//! The in-sandbox end: one connection, every process it starts, every file call.
//!
//! The session task owns the socket's read half, the table of running
//! processes and the tasks serving calls; the socket's write half belongs to a
//! writer task fed by two queues. Answers go unbounded and first, so a spawn's
//! answer reaches the supervisor before the process's first output. Output
//! and each process's exit go through one bounded queue, so they arrive in the
//! order they were said, and a process that writes faster than the supervisor
//! reads waits on its own full pipe. Nothing here is shared behind a lock: a
//! process is reached through its input queue and its stop token, and the
//! workspace handle is read-only but for the flag its connection's end sets.
//!
//! A guest hands in everything its agent serves with ([`guest`]). A suite
//! serves one in-process instead, behind the `test-util` feature: it binds a
//! socket, which needs no runtime and no workspace, so it holds its link
//! before any request is read, and hands in only the parts it tests.
//!
//! The guest has no thaw timer: the host owns the VM, and a frozen leaf thaws
//! on `env/thaw` or when the connection ends.

mod files;
mod launch;
mod process;
mod session;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncWrite, AsyncWriteExt as _};
#[cfg(any(test, feature = "test-util"))]
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use self::files::Workspace;
#[cfg(any(test, feature = "test-util"))]
use self::launch::Inherit;
use self::launch::Placement;
pub use self::launch::{DirectRootOps, Entry, InnerEnvironment, RootOps, Tenant};
use self::session::Session;
use af_guest_wire::AgentStream;
use af_guest_wire::Sizes;
use af_guest_wire::error::Result;
use af_guest_wire::tree::Tracker;

/// Output lines that may wait for the writer, across every process on the
/// connection: 64 pipe reads, about 1 MiB of output. Past it a process's
/// output waits.
const OUTPUT_LINES_IN_FLIGHT: usize = 64;

/// The guest agent took its socket and waits for the supervisor.
const EVENT_SERVE_STARTED: &str = "agent_serve_started";
/// The supervisor's connection closed and every process it started has ended.
const EVENT_SERVE_COMPLETED: &str = "agent_serve_completed";
/// The guest agent could not serve: no workspace, or no connection.
const EVENT_SERVE_FAILED: &str = "agent_serve_failed";

/// Where a guest agent's one supervisor connection comes from.
enum Link {
    /// A bound socket: the connection is the first one accepted.
    #[cfg(any(test, feature = "test-util"))]
    Bound(std::os::unix::net::UnixListener),
    /// A byte stream the supervisor is already on the far end of: a virtual
    /// machine's vsock connection.
    Streamed(Box<dyn AgentStream>),
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            #[cfg(any(test, feature = "test-util"))]
            Self::Bound(socket) => f.debug_tuple("Bound").field(socket).finish(),
            Self::Streamed(_) => f.write_str("Streamed"),
        }
    }
}

/// A guest agent holding its link, not yet serving.
#[derive(Debug)]
pub struct Server {
    link: Link,
    /// Where every process it starts is placed: a guest's tenant leaf, and
    /// where a suite's agent runs.
    placement: Arc<dyn Placement>,
    /// The environment every process it starts runs in: a guest's, and none
    /// in a suite's agent that names none.
    inner: Option<Arc<dyn InnerEnvironment>>,
    /// The read clamp and the frame cap its starter chose.
    sizes: Sizes,
    /// What records the workspace's changes between a save's walks: a
    /// guest's, and none in a suite's agent that names none, whose saves
    /// read every entry.
    tracker: Option<Arc<dyn Tracker>>,
}

/// A microVM's guest agent on `stream`, the host's vsock connection.
///
/// Every process it starts is placed in `tenant`'s leaf and runs inside
/// `inner`, which it renews when the host asks while it stays outside, as the
/// guest's root service; a save's walk reads only what `tracker` says was
/// touched since the last committed one; and every read and line is held to
/// `sizes`, which the runner that started the guest chose and connects its
/// client with. The three are shared, so each connection a guest serves in
/// turn places into one leaf, enters one environment and drains one record.
#[must_use]
pub fn guest(
    stream: impl AgentStream + 'static,
    tenant: Arc<Tenant>,
    inner: Arc<dyn InnerEnvironment>,
    tracker: Arc<dyn Tracker>,
    sizes: Sizes,
) -> Server {
    Server {
        link: Link::Streamed(Box::new(stream)),
        placement: tenant,
        inner: Some(inner),
        sizes,
        tracker: Some(tracker),
    }
}

/// Claims `socket` for the guest agent, which serves the first connection.
///
/// Synchronous, and needs no runtime: a caller binds first, then serves
/// with what it kept.
///
/// # Errors
/// When `socket` exists already or cannot be created.
#[cfg(any(test, feature = "test-util"))]
pub fn bind(socket: &Path) -> Result<Server> {
    let socket = std::os::unix::net::UnixListener::bind(socket)?;
    socket.set_nonblocking(true)?;
    Ok(Server::over(Link::Bound(socket)))
}

/// Takes `stream`, a connection the supervisor already holds the far end of,
/// for a guest agent with no leaf, no inner environment, no tracker and the
/// default sizes, until a `with_` names one.
#[cfg(any(test, feature = "test-util"))]
#[must_use]
pub fn streamed(stream: impl AgentStream + 'static) -> Server {
    Server::over(Link::Streamed(Box::new(stream)))
}

#[cfg(any(test, feature = "test-util"))]
impl Server {
    /// A guest agent on `link` whose processes run where it does.
    fn over(link: Link) -> Self {
        Self {
            link,
            placement: Arc::new(Inherit),
            inner: None,
            sizes: Sizes::DEFAULT,
            tracker: None,
        }
    }

    /// Has a save's walk read only what `tracker` says was touched since
    /// the last committed one. Shared, so every connection a guest serves in
    /// turn drains one record; a guest agent given none reads every entry
    /// at every save.
    #[must_use]
    pub fn with_tracker(self, tracker: Arc<dyn Tracker>) -> Self {
        Self {
            tracker: Some(tracker),
            ..self
        }
    }

    /// Starts every process inside `inner`, and renews `inner` when the
    /// supervisor asks: the guest agent stays outside it, as the sandbox's root
    /// service.
    #[must_use]
    pub fn with_inner(self, inner: Arc<dyn InnerEnvironment>) -> Self {
        Self {
            inner: Some(inner),
            ..self
        }
    }

    /// Starts every process in `tenant`'s leaf instead, refusing a spawn
    /// whose process cannot move there. Shared, so every connection a guest
    /// serves in turn places into one leaf and judges by one count.
    #[must_use]
    pub fn with_tenant(self, tenant: Arc<Tenant>) -> Self {
        Self {
            placement: tenant,
            ..self
        }
    }

    /// Clamps every read to `sizes.max_read_bytes` and reads no line longer
    /// than `sizes.max_frame_bytes`: what the runner that started it chose,
    /// and connects its client with.
    #[must_use]
    pub const fn with_sizes(mut self, sizes: Sizes) -> Self {
        self.sizes = sizes;
        self
    }
}

impl Server {
    /// Serves one supervisor connection, confining file calls and working
    /// directories to `root`, until the connection closes.
    ///
    /// Every process the connection started has ended when this returns: a
    /// connection that closes takes its processes with it.
    ///
    /// # Errors
    /// When `root` cannot be opened, or no connection arrives.
    pub async fn serve(self, root: &Path) -> Result<()> {
        let event = EVENT_SERVE_STARTED;
        tracing::info!(event, "the guest agent is waiting for its supervisor");
        let served = accept(self, root).await;
        match &served {
            Ok(()) => {
                let event = EVENT_SERVE_COMPLETED;
                tracing::info!(event, "the guest agent's connection closed");
            }
            Err(failure) => {
                let event = EVENT_SERVE_FAILED;
                let error_code = failure.code().as_str();
                let reason = failure.wire_message();
                tracing::warn!(event, error_code, reason, "the guest agent could not serve");
            }
        }
        served
    }
}

/// [`bind`] then [`Server::serve`], for a caller with nothing to do between.
///
/// # Errors
/// As [`bind`] and [`Server::serve`].
#[cfg(any(test, feature = "test-util"))]
pub async fn serve(socket: &Path, root: &Path) -> Result<()> {
    bind(socket)?.serve(root).await
}

/// Takes `server`'s one connection, waited for where its socket is bound,
/// and serves it over `root` to its end.
async fn accept(server: Server, root: &Path) -> Result<()> {
    let workspace = Arc::new(Workspace::open(root)?);
    let (read, write) = tokio::io::split(match server.link {
        #[cfg(any(test, feature = "test-util"))]
        Link::Bound(socket) => {
            Box::new(UnixListener::from_std(socket)?.accept().await?.0) as Box<dyn AgentStream>
        }
        Link::Streamed(stream) => stream,
    });
    let (answers, answered) = mpsc::unbounded_channel();
    let (output, said) = mpsc::channel(OUTPUT_LINES_IN_FLIGHT);
    let writer_stop = CancellationToken::new();
    let writer = tokio::spawn(write_lines(write, answered, said, writer_stop.clone()));
    Session::new(
        workspace,
        server.placement,
        server.inner,
        server.tracker,
        answers,
        output,
        server.sizes,
    )
    .with_writer_stop(writer_stop)
    .run(read)
    .await;
    // The session dropped the last senders, so the writer drains and ends.
    Ok(writer.await?)
}

/// Bounded flush window for queued answers after read EOF so a reading peer
/// receives final refusal frames while a wedged peer cannot stall teardown.
const DRAIN_WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// Writes every queued line until both queues close, the socket fails, or the
/// read side reaches EOF and cancels `stop` to prevent a stalled write half
/// from wedging session teardown.
async fn write_lines(
    mut write: impl AsyncWrite + Unpin,
    mut answers: mpsc::UnboundedReceiver<Bytes>,
    mut output: mpsc::Receiver<Bytes>,
    stop: CancellationToken,
) {
    let mut answers_open = true;
    let mut output_open = true;
    while answers_open || output_open {
        let line = tokio::select! {
            biased;
            next = answers.recv(), if answers_open => {
                let Some(line) = next else {
                    answers_open = false;
                    continue;
                };
                line
            }
            next = output.recv(), if output_open => {
                let Some(line) = next else {
                    output_open = false;
                    continue;
                };
                line
            }
            () = stop.cancelled() => {
                drop(output);
                drain_answers(&mut write, &mut answers).await;
                return;
            }
        };
        tokio::select! {
            biased;
            () = stop.cancelled() => {
                drop(output);
                if write_bounded(&mut write, &line).await {
                    drain_answers(&mut write, &mut answers).await;
                }
                return;
            }
            res = write.write_all(&line) => {
                if res.is_err() {
                    return;
                }
            }
        }
    }
}

async fn drain_answers(
    write: &mut (impl AsyncWrite + Unpin),
    answers: &mut mpsc::UnboundedReceiver<Bytes>,
) {
    while let Ok(pending) = answers.try_recv() {
        if !write_bounded(write, &pending).await {
            return;
        }
    }
    let _flushed = tokio::time::timeout(DRAIN_WRITE_TIMEOUT, write.flush()).await;
}

async fn write_bounded(write: &mut (impl AsyncWrite + Unpin), line: &[u8]) -> bool {
    matches!(
        tokio::time::timeout(DRAIN_WRITE_TIMEOUT, write.write_all(line)).await,
        Ok(Ok(()))
    )
}

#[cfg(test)]
mod host_tests;
#[cfg(test)]
mod quiesce_tests;
#[cfg(test)]
mod refusal_tests;
#[cfg(test)]
mod tests;
