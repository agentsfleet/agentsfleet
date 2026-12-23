//! Session teardown, kill finalization, and run-end `close_all`.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Notify;

use super::book::{
    LiveState, ProcessLifecycle, SessionEntry, StopIntent, completed, push_event, render_tail,
};
use super::watcher::EVENT_TAIL_BYTES;
use super::{EVENT_KILL_REFUSED, ProcessEvent, ProcessExitKind, Sessions};
use crate::tools::env::{Ending, Env, ProcessId};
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

    /// Kills every open session at run end and returns how many were running.
    pub async fn close_all(&self, env: &dyn Env) -> usize {
        let open = std::mem::take(&mut self.lock_book().open);
        let mut running = 0;
        for (id, entry) in open {
            if self.terminate_entry(env, id, entry, true).await {
                running += 1;
            }
        }
        running
    }

    pub(super) async fn terminate_entry(
        &self,
        env: &dyn Env,
        id: ProcessId,
        entry: SessionEntry,
        on_run_end: bool,
    ) -> bool {
        let still_running = {
            let mut guard = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
            match &mut guard.lifecycle {
                ProcessLifecycle::Running { stop } => {
                    *stop = if on_run_end && entry.daemon {
                        StopIntent::Migrate
                    } else {
                        StopIntent::Kill
                    };
                    true
                }
                ProcessLifecycle::Finished { .. } => false,
            }
        };
        let refused = if still_running {
            env.kill(id).await.err()
        } else {
            None
        };
        if let Some(refused) = &refused {
            let session_id = id.get();
            let (error_code, reason) = (refused.log_code(), refused.log_reason());
            tracing::debug!(error_code, session_id, reason, event = EVENT_KILL_REFUSED);
        }
        let exit_kind = if on_run_end && entry.daemon {
            ProcessExitKind::Migrated
        } else {
            ProcessExitKind::Killed
        };
        // The watcher may have seen Ended while kill was pending, and queued
        // the event itself. Otherwise the exit is recorded here: a model
        // waiting on a command killed to make room is told by the event,
        // while `close_all` answers its caller the count and queues none. A
        // command whose kill was refused may still run, so no event says it
        // exited.
        let notify = !on_run_end && refused.is_none();
        self.retire(id, entry, Ending::Interrupted, exit_kind, notify);
        still_running
    }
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
