//! Background process registry, bounded host-side output tails, and reactive
//! [`ProcessEvent`] notifications for a run.

mod book;
mod lifecycle;
mod tail;
mod types;
mod watcher;

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use self::book::{
    AbortGuard, Book, LiveState, ProcessLifecycle, SessionEntry, StopIntent, render_tail,
    snapshot_finished, snapshot_open,
};
pub(crate) use self::lifecycle::kill_refused;
use self::tail::TailBuffer;
pub use self::types::{
    DaemonRecord, ProcessEvent, ProcessExitKind, ProcessExitObserver, ProcessRecord, StartedProcess,
};
use self::watcher::{WatchTarget, spawn_watcher};
use crate::tools::env::{Env, Process, ProcessId};
use crate::tools::process::saturating_millis;

/// Maximum concurrent open background processes per run unless overridden.
// limit: TL04
pub const SESSIONS_PER_RUN_MAX: usize = 64;
/// Most recently used open processes protected from capacity pruning, or all
/// but one of a registry that holds no more than this.
pub const SESSIONS_PROTECTED: usize = 8;
/// Event emitted when a background process opens.
pub const EVENT_STARTED: &str = "exec_session_started";
/// Event emitted when a background process leaves the open table.
pub const EVENT_COMPLETED: &str = "exec_session_completed";
/// Event emitted when killing a session is refused by the environment.
pub const EVENT_KILL_REFUSED: &str = "exec_session_kill_refused";

/// The background processes a run keeps open across calls.
///
/// The loop never ends them: the embedder calls [`Sessions::close_all`] when
/// the run ends, which kills every command still open.
pub struct Sessions {
    book: Arc<Mutex<Book>>,
    max: usize,
    events: Arc<Mutex<VecDeque<ProcessEvent>>>,
    started: Arc<Mutex<VecDeque<StartedProcess>>>,
    event_notify: Arc<Notify>,
    observer: Option<ProcessExitObserver>,
}

impl fmt::Debug for Sessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessions")
            .field("max", &self.max)
            .finish_non_exhaustive()
    }
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new(SESSIONS_PER_RUN_MAX)
    }
}

/// Held reservation slot until its process is registered or dropped.
#[derive(Debug)]
pub struct Slot<'a>(Option<&'a Sessions>);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if let Some(sessions) = self.0.take() {
            let mut book = sessions.lock_book();
            book.reserved = book.reserved.saturating_sub(1);
        }
    }
}

impl Sessions {
    /// Creates a registry holding at most `max` concurrent open processes.
    #[must_use]
    pub fn new(max: usize) -> Self {
        Self {
            book: Arc::default(),
            max,
            events: Arc::default(),
            started: Arc::default(),
            event_notify: Arc::new(Notify::new()),
            observer: None,
        }
    }

    /// Installs an observer notified once per backgrounded process termination.
    #[must_use]
    pub fn with_exit_observer(mut self, observer: ProcessExitObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    /// True when no slot is reserved and zero non-daemon processes are open.
    /// Running `daemon = true` processes allow mid-run boundary checkpoints.
    #[must_use]
    pub fn is_quiescent(&self) -> bool {
        let book = self.lock_book();
        book.reserved == 0 && book.open.values().all(|entry| entry.daemon)
    }

    /// True when at least one non-daemon background process is currently live.
    /// A command still in its inline wait is not one: the call that waits
    /// hears its end, and no event tells of it.
    #[must_use]
    pub fn has_active_ephemeral(&self) -> bool {
        let book = self.lock_book();
        let mut open = book.open.values();
        open.any(|entry| entry.backgrounded && !entry.daemon)
    }

    /// True when at least one unread [`ProcessEvent`] is waiting in the queue.
    #[must_use]
    pub fn has_queued_events(&self) -> bool {
        !self
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// True when either an ephemeral background process is still running or an
    /// unread [`ProcessEvent`] is waiting to wake the loop.
    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        self.has_active_ephemeral() || self.has_queued_events()
    }

    /// Lists running `daemon = true` processes so checkpoints record them.
    #[must_use]
    pub fn running_daemons(&self) -> Vec<DaemonRecord> {
        let book = self.lock_book();
        book.open
            .iter()
            .filter(|(_id, entry)| entry.daemon)
            .map(|(id, entry)| DaemonRecord {
                process_id: id.get(),
                command_line: entry.command_line.clone(),
            })
            .collect()
    }

    /// Drains all queued [`ProcessEvent`] notifications without blocking.
    #[must_use]
    pub fn drain_events(&self) -> Vec<ProcessEvent> {
        let mut queue = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        queue.drain(..).collect()
    }

    /// Waits cancel-safely until the next [`ProcessEvent`] arrives.
    pub async fn next_event(&self) -> ProcessEvent {
        loop {
            let notified = self.event_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let event = self
                .events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            if let Some(event) = event {
                return event;
            }
            notified.await;
        }
    }

    /// Reserves capacity for one process, killing an older unprotected one if
    /// full: a backgrounded one killed for it has its exit event queued. One
    /// the environment refuses to kill may still run, so it stays open, for
    /// [`Sessions::close_all`] to end with the run.
    pub async fn make_room(&self, env: &dyn Env) -> Slot<'_> {
        let pruned = {
            let mut book = self.lock_book();
            book.reserved += 1;
            let full = book.staying() + book.reserved > self.max;
            full.then(|| book.prune_candidate(self.max)).flatten()
        };
        let slot = Slot(Some(self));
        match pruned {
            Some((id, Some(ended))) => self.pruned(id, ended),
            Some((id, None)) => self.prune(env, id).await,
            None => {}
        }
        slot
    }

    /// Registers a freshly spawned process before its inline wait begins so
    /// cancellation mid-wait still cleans it up via [`Sessions::close_all`].
    pub fn register_starting(
        &self,
        mut slot: Slot<'_>,
        id: ProcessId,
        command_line: &str,
        daemon: bool,
        edge_bytes: usize,
    ) {
        let mut book = self.lock_book();
        slot.0 = None;
        book.reserved = book.reserved.saturating_sub(1);
        let used = book.used();
        let state = Arc::new(Mutex::new(LiveState {
            tail: TailBuffer::new(edge_bytes),
            lifecycle: ProcessLifecycle::Running {
                stop: StopIntent::None,
            },
            status_polls_since_event: 0,
        }));
        book.open.insert(
            id,
            SessionEntry {
                command_line: command_line.to_owned(),
                daemon,
                used,
                started_at: Instant::now(),
                backgrounded: false,
                state,
                exit_done: Arc::new(Notify::new()),
                watcher: None,
            },
        );
    }

    /// Removes a process that finished inline before auto-backgrounding.
    pub fn finish_inline(&self, id: ProcessId) {
        self.lock_book().open.remove(&id);
    }

    /// Promotes a still-running process into a tracked background session with
    /// a dedicated host-side event reader and bounded output tail.
    pub fn promote_background(
        &self,
        id: ProcessId,
        process: Process,
        initial_output: &[u8],
        notification_timeout: Option<Duration>,
    ) {
        let session_id = id.get();
        tracing::debug!(session_id, event = EVENT_STARTED);
        let mut book = self.lock_book();
        let Some(entry) = book.open.get_mut(&id) else {
            return;
        };
        entry.backgrounded = true;
        let mut started = self.started.lock().unwrap_or_else(PoisonError::into_inner);
        if started.len() >= book::MAX_QUEUED_EVENTS {
            started.pop_front();
        }
        started.push_back(StartedProcess {
            process_id: id,
            command_line: entry.command_line.clone(),
            daemon: entry.daemon,
        });
        drop(started);
        if !initial_output.is_empty() {
            entry
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .tail
                .push(initial_output);
        }
        let target = WatchTarget {
            id,
            command_line: entry.command_line.clone(),
            daemon: entry.daemon,
            started_at: entry.started_at,
            state: Arc::clone(&entry.state),
            exit_done: Arc::clone(&entry.exit_done),
            book: Arc::clone(&self.book),
            events: Arc::clone(&self.events),
            event_notify: Arc::clone(&self.event_notify),
            observer: self.observer.clone(),
        };
        entry.watcher = Some(AbortGuard::new(spawn_watcher(
            target,
            process,
            notification_timeout,
        )));
    }

    /// Lists all backgrounded open and recently finished processes in ID order.
    #[must_use]
    pub fn list(&self) -> Vec<ProcessRecord> {
        let book = self.lock_book();
        let mut out: Vec<ProcessRecord> = book
            .open
            .iter()
            .filter(|(_id, entry)| entry.backgrounded)
            .map(|(id, entry)| snapshot_open(*id, entry))
            .chain(
                book.finished
                    .iter()
                    .map(|(id, entry)| snapshot_finished(*id, entry, 0)),
            )
            .collect();
        out.sort_unstable_by_key(|record| record.process_id);
        out
    }

    /// Returns status and bounded output tail for one process, incrementing its
    /// consecutive-poll counter when still running.
    #[must_use]
    pub fn status(&self, id: ProcessId, max_tail_bytes: usize) -> Option<ProcessRecord> {
        let mut book = self.lock_book();
        let used = book.used();
        if let Some(entry) = book.open.get_mut(&id) {
            entry.used = used;
            let mut guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
            let running = guard.lifecycle.is_running();
            if running {
                guard.status_polls_since_event = guard.status_polls_since_event.saturating_add(1);
            }
            let polls = guard.status_polls_since_event;
            let output_tail = render_tail(&guard.tail, max_tail_bytes);
            return Some(ProcessRecord {
                process_id: id,
                command_line: entry.command_line.clone(),
                daemon: entry.daemon,
                running,
                elapsed_ms: saturating_millis(entry.started_at.elapsed()),
                exit_code: guard.lifecycle.exit_code(),
                exit_kind: guard.lifecycle.exit_kind(),
                output_tail,
                status_polls_since_event: polls,
            });
        }
        book.finished
            .get(&id)
            .map(|entry| snapshot_finished(id, entry, max_tail_bytes))
    }

    fn lock_book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
