//! Session teardown, kill finalization, and run-end `close_all`.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Notify;

use super::book::{
    LiveState, ProcessLifecycle, SessionEntry, StopIntent, completed, push_event, render_tail,
};
use super::watcher::EVENT_TAIL_BYTES;
use super::{EVENT_KILL_REFUSED, ProcessEvent, ProcessExitKind, Sessions};
use crate::tools::env::{Ending, Env, EnvError, ProcessId};
use crate::tools::process::saturating_millis;

impl Sessions {
    /// Drains start notices for newly auto-backgrounded processes (non-waking).
    #[must_use]
    pub fn drain_started(&self) -> Vec<super::StartedProcess> {
        self.started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }

    /// Returns `Some(true)` if `id` is running, `Some(false)` if exited, or `None` if unknown.
    #[must_use]
    pub fn is_running(&self, id: ProcessId) -> Option<bool> {
        let book = self.lock_book();
        if let Some(entry) = book.open.get(&id) {
            return Some(
                entry
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .lifecycle
                    .is_running(),
            );
        }
        book.finished.contains_key(&id).then_some(false)
    }

    /// Marks a running process as explicitly killed before calling `env.kill(id)`.
    pub fn mark_kill_requested(&self, id: ProcessId) -> Option<Arc<Notify>> {
        let mut book = self.lock_book();
        let used = book.used();
        let entry = book.open.get_mut(&id)?;
        entry.used = used;
        let mut guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
        let ProcessLifecycle::Running { stop } = &mut guard.lifecycle else {
            return None;
        };
        *stop = StopIntent::Kill;
        drop(guard);
        Some(Arc::clone(&entry.exit_done))
    }

    /// Finalizes `id` immediately if the environment never emitted `Ended` after `kill`.
    pub fn force_finish(&self, id: ProcessId, ending: Ending, exit_kind: ProcessExitKind) {
        let Some(entry) = self.lock_book().open.remove(&id) else {
            return;
        };
        self.retire(id, entry, ending, exit_kind, true);
    }

    /// Moves `entry`, already taken from the open table, to the finished
    /// history as `ending` and `exit_kind`, unless its watcher recorded an
    /// exit first, which is then the one kept.
    ///
    /// Whichever side records the exit is the one that logs it, tells the
    /// observer and queues the exit event, so a backgrounded process gets
    /// each once. With `notify` unset, an exit recorded here queues no event.
    fn retire(
        &self,
        id: ProcessId,
        entry: SessionEntry,
        ending: Ending,
        exit_kind: ProcessExitKind,
        notify: bool,
    ) {
        let elapsed_ms = saturating_millis(entry.started_at.elapsed());
        let (ending, exit_kind, tail) = mark_recorded(&entry.state, ending, exit_kind);
        self.lock_book().insert_finished(
            id,
            entry.command_line.clone(),
            entry.daemon,
            elapsed_ms,
            ending.exit_code(),
            exit_kind,
            entry.state,
        );
        if let Some(tail) = tail {
            completed(id, ending);
            if entry.backgrounded {
                if let Some(observer) = &self.observer {
                    observer(entry.daemon, exit_kind);
                }
                if notify {
                    push_event(
                        &self.events,
                        &self.event_notify,
                        ProcessEvent::Exited {
                            process_id: id,
                            command_line: entry.command_line,
                            daemon: entry.daemon,
                            exit_kind,
                            exit_code: ending.exit_code(),
                            ending,
                            elapsed_ms,
                            output_tail: tail,
                        },
                    );
                }
            }
        }
        entry.exit_done.notify_waiters();
    }

    /// Kills `id` for another process to take its place, and records it as
    /// killed unless its watcher records how it ended first.
    ///
    /// It stays open until the kill is answered, so a run that ends meanwhile
    /// still ends it. A process the environment no longer holds is gone, and
    /// recorded so. One it refuses to kill may still run: it stays open and
    /// its exit is told when it comes.
    pub(super) async fn prune(&self, env: &dyn Env, id: ProcessId) {
        let _asked = self.kill_asked(id);
        if let Err(refused) = env.kill(id).await
            && kill_refused(id, &refused)
        {
            return;
        }
        let gone = self.lock_book().open.remove(&id);
        if let Some(entry) = gone {
            self.pruned(id, entry);
        }
    }

    /// Records `entry`, which gave its place up and left the open table, as
    /// killed, unless it had ended by itself.
    pub(super) fn pruned(&self, id: ProcessId, entry: SessionEntry) {
        let (ending, exit_kind) = (Ending::Interrupted, ProcessExitKind::Killed);
        self.retire(id, entry, ending, exit_kind, true);
    }

    /// Holds that `id` is being killed, until the kill is answered.
    pub(in crate::tools::process) const fn kill_asked(&self, id: ProcessId) -> KillAsked<'_> {
        KillAsked {
            sessions: self,
            pending: Some(id),
        }
    }

    /// Kills every open session at run end and returns how many were running.
    /// Dropped midway, it leaves the one it was closing and the ones it did not
    /// reach for the next call.
    pub async fn close_all(&self, env: &dyn Env) -> usize {
        let mut running = 0;
        loop {
            let next = self.lock_book().open.pop_first();
            let Some(taken) = next else {
                return running;
            };
            let closing = Closing {
                sessions: self,
                taken: Some(taken),
            };
            if closing.close(env).await {
                running += 1;
            }
        }
    }
}

/// A process taken from the open table to be ended with the run. Dropped before
/// its kill is answered, it goes back, so the next close ends and records it.
struct Closing<'a> {
    sessions: &'a Sessions,
    taken: Option<(ProcessId, SessionEntry)>,
}

impl Closing<'_> {
    /// Kills the process and answers whether it was running. The caller reads
    /// the count, so no exit event is queued.
    async fn close(mut self, env: &dyn Env) -> bool {
        let Some((id, entry)) = &self.taken else {
            return false;
        };
        let id = *id;
        let (intent, exit_kind) = if entry.daemon {
            (StopIntent::Migrate, ProcessExitKind::Migrated)
        } else {
            (StopIntent::Kill, ProcessExitKind::Killed)
        };
        let still_running = {
            let mut guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
            match &mut guard.lifecycle {
                ProcessLifecycle::Running { stop } => {
                    *stop = intent;
                    true
                }
                ProcessLifecycle::Finished { .. } => false,
            }
        };
        if still_running && let Err(refused) = env.kill(id).await {
            kill_refused(id, &refused);
        }
        if let Some((id, entry)) = self.taken.take() {
            let ending = Ending::Interrupted;
            self.sessions.retire(id, entry, ending, exit_kind, false);
        }
        still_running
    }
}

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        if let Some((id, entry)) = self.taken.take() {
            self.sessions.lock_book().open.insert(id, entry);
        }
    }
}

/// A kill asked of the environment. Dropped with the process still open, the
/// kill was refused or nobody waited for its answer: the process may run on, so
/// it takes its place back, and when it ends it ended by itself. It counts as
/// just used, so the next to need room asks for another's place first.
#[derive(Debug)]
pub(in crate::tools::process) struct KillAsked<'a> {
    sessions: &'a Sessions,
    /// The process, until its kill is accepted.
    pending: Option<ProcessId>,
}

impl KillAsked<'_> {
    /// The environment killed it: however its end is heard, it was killed.
    pub(in crate::tools::process) fn accepted(mut self) {
        self.pending = None;
    }
}

impl Drop for KillAsked<'_> {
    fn drop(&mut self) {
        let Some(id) = self.pending else {
            return;
        };
        let mut book = self.sessions.lock_book();
        book.stop_as(id, StopIntent::None);
        let used = book.used();
        if let Some(entry) = book.open.get_mut(&id) {
            entry.used = used;
        }
    }
}

/// Logs why the environment would not kill `id`, and answers whether it may
/// still run. One the environment no longer holds had ended already, so only
/// the others warn.
pub(crate) fn kill_refused(id: ProcessId, refused: &EnvError) -> bool {
    let session_id = id.get();
    let (error_code, reason) = (refused.log_code(), refused.log_reason());
    let may_run = !refused.is_unknown_process();
    if may_run {
        tracing::warn!(error_code, session_id, reason, event = EVENT_KILL_REFUSED);
    } else {
        tracing::debug!(error_code, session_id, reason, event = EVENT_KILL_REFUSED);
    }
    may_run
}

fn mark_recorded(
    state: &Mutex<LiveState>,
    ending: Ending,
    exit_kind: ProcessExitKind,
) -> (Ending, ProcessExitKind, Option<String>) {
    let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
    if let ProcessLifecycle::Finished { ending, exit_kind } = guard.lifecycle {
        return (ending, exit_kind, None);
    }
    guard.lifecycle = ProcessLifecycle::Finished { ending, exit_kind };
    (
        ending,
        exit_kind,
        Some(render_tail(&guard.tail, EVENT_TAIL_BYTES)),
    )
}
