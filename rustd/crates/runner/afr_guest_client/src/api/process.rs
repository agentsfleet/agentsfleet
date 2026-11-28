//! A process the guest agent starts: how it is asked for, what names it, and
//! what it says.

use std::collections::BTreeMap;
use std::time::Duration;

use bytes::Bytes;

use crate::events::Events;
use af_guest_wire::{Ending, Stream};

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
