//! Internal process table, capacity pruning, and finished-history snapshots.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use tokio::sync::Notify;

use super::tail::TailBuffer;
use super::{EVENT_COMPLETED, ProcessEvent, ProcessExitKind, ProcessRecord, SESSIONS_PROTECTED};
use crate::tools::env::{Ending, ProcessId};
use crate::tools::process::saturating_millis;

/// Maximum finished process records retained for `manage_process` inspection.
// limit: TL05
const FINISHED_HISTORY_MAX: usize = 256;
/// Maximum queued [`ProcessEvent`] notifications kept in memory.
// limit: TL05
pub(super) const MAX_QUEUED_EVENTS: usize = 1024;

/// Termination intent recorded before the process exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopIntent {
    None,
    Kill,
    Migrate,
}

/// Process execution state shared between the watcher and `Sessions`.
#[derive(Debug, Clone, Copy)]
pub(super) enum ProcessLifecycle {
    Running {
        stop: StopIntent,
    },
    Finished {
        ending: Ending,
        exit_kind: ProcessExitKind,
    },
}

impl ProcessLifecycle {
    pub(super) const fn is_running(self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub(super) const fn is_being_killed(self) -> bool {
        matches!(
            self,
            Self::Running {
                stop: StopIntent::Kill
            }
        )
    }

    pub(super) const fn exit_code(self) -> Option<i32> {
        match self {
            Self::Running { .. } => None,
            Self::Finished { ending, .. } => ending.exit_code(),
        }
    }

    pub(super) const fn exit_kind(self) -> Option<ProcessExitKind> {
        match self {
            Self::Running { .. } => None,
            Self::Finished { exit_kind, .. } => Some(exit_kind),
        }
    }
}

/// Mutable per-process state shared between the watcher task and `Sessions`.
#[derive(Debug)]
pub(super) struct LiveState {
    pub(super) tail: TailBuffer,
    pub(super) lifecycle: ProcessLifecycle,
    pub(super) status_polls_since_event: u32,
}

/// Aborts a spawned watcher task if the owning entry is dropped before it
/// finishes cleanly.
#[derive(Debug)]
pub(super) struct AbortGuard(Option<tokio::task::AbortHandle>);

impl AbortGuard {
    pub(super) const fn new(handle: tokio::task::AbortHandle) -> Self {
        Self(Some(handle))
    }

    pub(super) fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for AbortGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

/// One open background (or starting) process entry.
#[derive(Debug)]
pub(super) struct SessionEntry {
    pub(super) command_line: String,
    pub(super) daemon: bool,
    pub(super) used: u64,
    pub(super) started_at: Instant,
    pub(super) backgrounded: bool,
    pub(super) state: Arc<Mutex<LiveState>>,
    pub(super) exit_done: Arc<Notify>,
    pub(super) watcher: Option<AbortGuard>,
}

impl SessionEntry {
    fn lifecycle(&self) -> ProcessLifecycle {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.lifecycle
    }
}

/// Completed process metadata retained for `manage_process(list | status)`.
#[derive(Debug)]
pub(super) struct FinishedEntry {
    pub(super) command_line: String,
    pub(super) daemon: bool,
    pub(super) elapsed_ms: u64,
    pub(super) exit_code: Option<i32>,
    pub(super) exit_kind: ProcessExitKind,
    pub(super) state: Arc<Mutex<LiveState>>,
}

#[derive(Debug, Default)]
pub(super) struct Book {
    pub(super) open: BTreeMap<ProcessId, SessionEntry>,
    pub(super) finished: BTreeMap<ProcessId, FinishedEntry>,
    pub(super) reserved: usize,
    pub(super) uses: u64,
}

impl Book {
    pub(super) const fn used(&mut self) -> u64 {
        self.uses += 1;
        self.uses
    }

    /// How many open processes are not being killed: one that is gives its
    /// place up already.
    pub(super) fn staying(&self) -> usize {
        let going = |entry: &&SessionEntry| entry.lifecycle().is_being_killed();
        self.open.len() - self.open.values().filter(going).count()
    }

    /// The process to give up for another: the least recently used one that
    /// has ended, else the least recently used, of those that are neither
    /// protected nor being killed already. One that has ended leaves the
    /// table here, with its entry. One that runs stays in it, marked as being
    /// killed, until its kill is answered. A table of `max` places always has
    /// one to give.
    pub(super) fn prune_candidate(
        &mut self,
        max: usize,
    ) -> Option<(ProcessId, Option<SessionEntry>)> {
        let mut by_use: Vec<(u64, ProcessId, bool)> = self
            .open
            .iter()
            .map(|(id, entry)| (entry.used, *id, entry.lifecycle()))
            .filter(|(_used, _id, lifecycle)| !lifecycle.is_being_killed())
            .map(|(used, id, lifecycle)| (used, id, !lifecycle.is_running()))
            .collect();
        by_use.sort_unstable();
        let unprotected = by_use
            .len()
            .saturating_sub(SESSIONS_PROTECTED.min(max.saturating_sub(1)));
        let candidates = by_use.get(..unprotected).unwrap_or_default();
        let &(_used, id, ended) = candidates
            .iter()
            .find(|(_used, _id, ended)| *ended)
            .or_else(|| candidates.first())?;
        if ended {
            return Some((id, self.open.remove(&id)));
        }
        self.stop_as(id, StopIntent::Kill);
        Some((id, None))
    }

    /// Moves `id`, which its watcher saw end, to the finished history.
    pub(super) fn finish(
        &mut self,
        id: ProcessId,
        ending: Ending,
        exit_kind: ProcessExitKind,
        elapsed_ms: u64,
    ) {
        let Some(mut entry) = self.open.remove(&id) else {
            return;
        };
        if let Some(watcher) = entry.watcher.as_mut() {
            watcher.disarm();
        }
        self.insert_finished(
            id,
            entry.command_line,
            entry.daemon,
            elapsed_ms,
            ending.exit_code(),
            exit_kind,
            entry.state,
        );
    }

    /// Records why `id` is about to end, or with [`StopIntent::None`] that it
    /// is not, and answers whether it runs. A process that ended already keeps
    /// how it did.
    pub(super) fn stop_as(&self, id: ProcessId, intent: StopIntent) -> bool {
        let Some(entry) = self.open.get(&id) else {
            return false;
        };
        let mut guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut guard.lifecycle {
            ProcessLifecycle::Running { stop } => {
                *stop = intent;
                true
            }
            ProcessLifecycle::Finished { .. } => false,
        }
    }

    #[expect(clippy::too_many_arguments, reason = "internal book insertion helper")]
    pub(super) fn insert_finished(
        &mut self,
        id: ProcessId,
        command_line: String,
        daemon: bool,
        elapsed_ms: u64,
        exit_code: Option<i32>,
        exit_kind: ProcessExitKind,
        state: Arc<Mutex<LiveState>>,
    ) {
        if self.finished.len() >= FINISHED_HISTORY_MAX
            && let Some(&oldest) = self.finished.keys().next()
        {
            self.finished.remove(&oldest);
        }
        self.finished.insert(
            id,
            FinishedEntry {
                command_line,
                daemon,
                elapsed_ms,
                exit_code,
                exit_kind,
                state,
            },
        );
    }
}

pub(super) fn snapshot_open(id: ProcessId, entry: &SessionEntry) -> ProcessRecord {
    let guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
    ProcessRecord {
        process_id: id,
        command_line: entry.command_line.clone(),
        daemon: entry.daemon,
        running: guard.lifecycle.is_running(),
        elapsed_ms: saturating_millis(entry.started_at.elapsed()),
        exit_code: guard.lifecycle.exit_code(),
        exit_kind: guard.lifecycle.exit_kind(),
        output_tail: String::new(),
        status_polls_since_event: guard.status_polls_since_event,
    }
}

pub(super) fn snapshot_finished(
    id: ProcessId,
    entry: &FinishedEntry,
    max_tail_bytes: usize,
) -> ProcessRecord {
    let guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
    ProcessRecord {
        process_id: id,
        command_line: entry.command_line.clone(),
        daemon: entry.daemon,
        running: false,
        elapsed_ms: entry.elapsed_ms,
        exit_code: entry.exit_code,
        exit_kind: Some(entry.exit_kind),
        output_tail: if max_tail_bytes == 0 {
            String::new()
        } else {
            render_tail(&guard.tail, max_tail_bytes)
        },
        status_polls_since_event: guard.status_polls_since_event,
    }
}

pub(super) fn push_event(
    queue: &Mutex<VecDeque<ProcessEvent>>,
    notify: &Notify,
    event: ProcessEvent,
) {
    let mut guard = queue.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= MAX_QUEUED_EVENTS {
        guard.pop_front();
    }
    guard.push_back(event);
    drop(guard);
    notify.notify_waiters();
}

pub(super) fn render_tail(tail: &TailBuffer, max_bytes: usize) -> String {
    tail.render(max_bytes)
}

pub(super) fn completed(id: ProcessId, ending: Ending) {
    let session_id = id.get();
    let ending = ending.kind();
    tracing::debug!(session_id, ending, event = EVENT_COMPLETED);
}
