//! What the supervisor asks of a sandbox, as the trait the agent loop calls.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::events::Events;
use af_guest_wire::error::{Result, file_calls_unsupported, no_inner_environment, no_tenant_leaf};
use af_guest_wire::protocol::QuiesceWalked;
use af_guest_wire::{
    AgentStream, Ending, FileContent, Found, Imported, Listing, Search, Sizes, Stream,
};

/// A process the guest agent started, unique for the life of one guest agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessId(u64);

impl ProcessId {
    /// Wraps the number the guest agent assigned.
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// The number the guest agent assigned.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What the guest agent says about one process after it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessEvent {
    /// A chunk of output.
    Output {
        /// Where it came from.
        stream: Stream,
        /// The bytes, unmodified; output need not be text.
        data: Bytes,
    },
    /// Output that fell between the head and the tail of what its reader had
    /// not read, dropped unread.
    Omitted {
        /// How many bytes.
        bytes: u64,
    },
    /// The last event a process produces.
    Ended {
        /// How it ended.
        ending: Ending,
        /// Whether output still arriving when it ended was left behind, so
        /// what was read is not all it said.
        output_abandoned: bool,
    },
}

/// A process to start: its program and arguments, and how to run it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spawn {
    argv: Vec<String>,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
    terminal: bool,
    timeout: Option<Duration>,
}

impl Spawn {
    /// Starts a request for `program`, with no arguments yet.
    #[must_use]
    pub fn program(program: impl Into<String>) -> Self {
        Self {
            argv: vec![program.into()],
            cwd: None,
            env: BTreeMap::new(),
            terminal: false,
            timeout: None,
        }
    }

    /// Appends one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.argv.push(arg.into());
        self
    }

    /// Appends every argument in order.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.argv.extend(args.into_iter().map(Into::into));
        self
    }

    /// Runs it in `cwd` rather than the workspace root.
    #[must_use]
    pub fn cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Sets one environment variable; the sandbox starts from an empty one.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    /// Runs it on a pseudo-terminal rather than pipes.
    #[must_use]
    pub const fn terminal(mut self) -> Self {
        self.terminal = true;
        self
    }

    /// Kills its group once `timeout` elapses.
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// The program followed by its arguments; never empty.
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The working directory, when one was set.
    #[must_use]
    pub fn working_directory(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    /// The environment it starts with.
    #[must_use]
    pub const fn environment(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    /// Whether it runs on a pseudo-terminal.
    #[must_use]
    pub const fn on_terminal(&self) -> bool {
        self.terminal
    }

    /// When the guest agent kills it, if ever.
    #[must_use]
    pub const fn time_limit(&self) -> Option<Duration> {
        self.timeout
    }
}

/// A started process: its identifier and the events it says.
///
/// The connection hands each process's output on without waiting for its
/// caller, so one caller slow to read never stalls the processes it shares
/// the connection with; what that caller has not read is bounded to a head
/// and a tail, and the rest is counted ([`Events`]).
#[derive(Debug)]
pub struct Process {
    /// What to name it in [`GuestAgent::write`] and [`GuestAgent::kill`].
    pub id: ProcessId,
    /// Output, then exactly one [`ProcessEvent::Ended`].
    pub events: Events,
}

impl Process {
    /// Reads the process to its end, handing each chunk of output to
    /// `output`; `None` when the channel closed before an ending arrived.
    pub async fn ended(mut self, mut output: impl FnMut(Stream, Bytes)) -> Option<Ending> {
        while let Some(event) = self.events.recv().await {
            match event {
                ProcessEvent::Output { stream, data } => output(stream, data),
                ProcessEvent::Omitted { .. } => {}
                ProcessEvent::Ended { ending, .. } => return Some(ending),
            }
        }
        None
    }
}

/// Processes and files inside one sandbox.
///
/// Every path is inside `/workspace`; one that escapes it, through `..` or a
/// symbolic link, is refused.
#[async_trait::async_trait]
pub trait GuestAgent: Send + Sync + fmt::Debug {
    /// Proves every previously accepted file operation has finished.
    ///
    /// # Errors
    /// Unsupported or unreachable guest agents cannot authorize a checkpoint.
    async fn recovery_idle(&self) -> Result<bool> {
        Err(file_calls_unsupported())
    }

    /// Whether no call it accepted still runs; a tenant process left behind
    /// is not counted, since the quiesce pause freezes it.
    ///
    /// # Errors
    /// As [`GuestAgent::recovery_idle`].
    async fn calls_idle(&self) -> Result<bool> {
        Err(file_calls_unsupported())
    }

    /// Stops every tenant process where it stands, the guest agent answering
    /// on; one with no tenant leaf refuses, as
    /// [`Error::is_no_tenant_leaf`](af_guest_wire::Error::is_no_tenant_leaf) reads.
    ///
    /// # Errors
    /// It has no leaf, or the leaf did not freeze and was thawed again.
    async fn freeze_tenant(&self) -> Result<()> {
        Err(no_tenant_leaf())
    }

    /// Lets every tenant process run on.
    ///
    /// # Errors
    /// It has no leaf, or the leaf did not thaw.
    async fn thaw_tenant(&self) -> Result<()> {
        Err(no_tenant_leaf())
    }

    /// The forks its sandbox's process cap has refused since the sandbox
    /// started. One that caps no process refuses none.
    ///
    /// # Errors
    /// The guest agent is unreachable, or its count could not be read.
    async fn pids_refused(&self) -> Result<u64> {
        Ok(0)
    }

    /// What this guest agent's link holds to: its read size, the output its
    /// events keep at each edge and its frame. A stand-in keeps the
    /// defaults.
    fn sizes(&self) -> Sizes {
        Sizes::DEFAULT
    }

    /// Starts a process and returns the channel its events arrive on.
    async fn spawn(&self, spawn: &Spawn) -> Result<Process>;

    /// Queues bytes for a running process's input.
    ///
    /// Answered once the bytes are queued, not once the process has read
    /// them, so a process that never reads cannot stall its caller; a write
    /// past the queue's bound is refused instead.
    async fn write(&self, process: ProcessId, data: Bytes) -> Result<()>;

    /// Ends a process and every descendant in its group.
    async fn kill(&self, process: ProcessId) -> Result<()>;

    /// Replaces the sandbox's read-only hosts map as a whole.
    async fn hosts(&self, _file: &str) -> Result<()> {
        Err(no_inner_environment())
    }

    /// Connects to a process listening on `port` in this guest.
    async fn dial_port(&self, _port: u32) -> io::Result<Box<dyn AgentStream>> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    // The file calls default to one refusal. Only the client serves them for
    // real; a stand-in guest agent overrides the ones its suite reaches and
    // inherits the refusal for the rest, rather than stubbing each.

    /// Reads a regular file, at most `max_bytes` of it.
    async fn read_file(&self, _path: &str, _max_bytes: u64) -> Result<FileContent> {
        Err(file_calls_unsupported())
    }

    /// Writes a regular file, replacing what was there.
    async fn write_file(&self, _path: &str, _data: Bytes) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Removes a regular file; a link, a directory or a device is refused.
    async fn delete_file(&self, _path: &str) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Lists a directory, up to the most one answer carries.
    async fn list_dir(&self, _path: &str) -> Result<Listing> {
        Err(file_calls_unsupported())
    }

    /// Walks below `search.path` once, on the sandbox's own disk, skipping
    /// `.git` and what `.gitignore` names and following no link, and answers
    /// its files, or the lines in them that hold its pattern, in path order,
    /// cut to one frame.
    async fn search(&self, _search: &Search) -> Result<Found> {
        Err(file_calls_unsupported())
    }

    /// Unpacks the tar stream `tree` under `at`, made when absent, each entry
    /// owned by the guest agent's user with its mode kept. One entry leaving the
    /// workspace, by its name or a link's target, refuses the whole import
    /// before anything is written.
    async fn import(
        &self,
        _at: &str,
        _tree: &mut (dyn AsyncRead + Send + Unpin),
    ) -> Result<Imported> {
        Err(file_calls_unsupported())
    }

    /// Writes `paths`, and everything below each, into `into` as a tar
    /// stream; a link is packed as a link, never followed.
    async fn export(
        &self,
        _paths: &[&str],
        _into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Walks the workspace under a save's pause and writes into `into`, as a
    /// tar stream, every entry whose identity changed since the quiesce that
    /// published `parent`; the whole workspace when it holds no identities
    /// for `parent`. The answer says which, and what is gone.
    ///
    /// # Errors
    /// The walk or the stream failed; the guest agent keeps no quiesce.
    async fn quiesce_walk(
        &self,
        _parent: Option<&str>,
        _into: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<QuiesceWalked> {
        Err(file_calls_unsupported())
    }

    /// Ends `quiesce`. With `generation`, the daemon committed it, and its
    /// identities are what the next walk against `generation` reads against.
    ///
    /// # Errors
    /// The guest agent holds no such quiesce.
    async fn quiesce_release(&self, _quiesce: u64, _generation: Option<&str>) -> Result<()> {
        Err(file_calls_unsupported())
    }

    /// Ends every process the sandbox's inner environment runs, empties the
    /// workspace and builds the environment again, without restarting the
    /// sandbox: a restore then imports its tree into the fresh workspace.
    /// Answers once no process of the old environment remains.
    ///
    /// # Errors
    /// The guest agent builds no inner environment, or it could not be torn
    /// down or built again.
    async fn renew(&self) -> Result<()> {
        Err(no_inner_environment())
    }
}

#[cfg(test)]
mod tests;
