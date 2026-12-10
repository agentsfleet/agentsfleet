//! Public data types for background process tracking and reactive notifications.

use std::sync::Arc;

use crate::tools::env::{Ending, ProcessId};

/// How a background process terminated, matching the closed metric label set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessExitKind {
    /// Terminated on its own (or timed out / OOM).
    Exited,
    /// Explicitly terminated via `manage_process(kill)` or run cancellation.
    Killed,
    /// Running daemon stopped due to turn-end stop or host migration.
    Migrated,
}

impl ProcessExitKind {
    /// Closed string label value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exited => "exited",
            Self::Killed => "killed",
            Self::Migrated => "migrated",
        }
    }
}

/// Reactive lifecycle notification pushed for auto-backgrounded processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessEvent {
    /// A non-daemon background process passed its `notification_timeout_ms`.
    StillRunning {
        /// Environment-assigned process identifier.
        process_id: ProcessId,
        /// Command line that launched the process.
        command_line: String,
        /// Elapsed wall time in milliseconds.
        elapsed_ms: u64,
        /// Recent bounded output tail.
        output_tail: String,
    },
    /// A background process exited or was killed.
    Exited {
        /// Environment-assigned process identifier.
        process_id: ProcessId,
        /// Command line that launched the process.
        command_line: String,
        /// Whether it was launched with `daemon = true`.
        daemon: bool,
        /// Closed exit classification (`exited`, `killed`, `migrated`).
        exit_kind: ProcessExitKind,
        /// Exit code when available.
        exit_code: Option<i32>,
        /// Underlying environment ending.
        ending: Ending,
        /// Elapsed wall time in milliseconds.
        elapsed_ms: u64,
        /// Recent bounded output tail.
        output_tail: String,
    },
}

/// Snapshot of one tracked background process for `manage_process`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRecord {
    /// Environment-assigned process identifier.
    pub process_id: ProcessId,
    /// Command line that started the process.
    pub command_line: String,
    /// Whether launched with `daemon = true`.
    pub daemon: bool,
    /// Whether still running.
    pub running: bool,
    /// Elapsed wall time in milliseconds.
    pub elapsed_ms: u64,
    /// Exit code once exited.
    pub exit_code: Option<i32>,
    /// Exit classification once exited.
    pub exit_kind: Option<ProcessExitKind>,
    /// Bounded output tail.
    pub output_tail: String,
    /// Consecutive `status` calls without an intervening event or output chunk.
    pub status_polls_since_event: u32,
}

/// Lightweight running-daemon metadata saved across checkpoints so resume can
/// inject `daemon_stopped_on_migrate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonRecord {
    /// Process identifier from the previous run.
    pub process_id: u64,
    /// Command line that started the daemon.
    pub command_line: String,
}

/// Notification recorded when a command auto-backgrounds into a tracked session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedProcess {
    /// Environment-assigned process identifier.
    pub process_id: ProcessId,
    /// Command line that started the background process.
    pub command_line: String,
    /// Whether launched with `daemon = true`.
    pub daemon: bool,
}

/// Optional embedder callback invoked once per backgrounded process termination.
pub type ProcessExitObserver = Arc<dyn Fn(bool, ProcessExitKind) + Send + Sync>;
