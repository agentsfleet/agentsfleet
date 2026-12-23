//! Background event reader for auto-backgrounded processes.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use super::book::{
    Book, LiveState, ProcessLifecycle, StopIntent, completed, push_event, render_tail,
};
use super::{ProcessEvent, ProcessExitKind, ProcessExitObserver};
use crate::tools::env::{Ending, Process, ProcessEvent as EnvEvent, ProcessId};
use crate::tools::process::saturating_millis;

/// Maximum bytes included in a `ProcessEvent` output tail snippet.
pub(super) const EVENT_TAIL_BYTES: usize = 4096;

/// Shared references handed to the background reader task for one process.
pub(super) struct WatchTarget {
    pub(super) id: ProcessId,
    pub(super) command_line: String,
    pub(super) daemon: bool,
    pub(super) started_at: Instant,
    pub(super) state: Arc<Mutex<LiveState>>,
    pub(super) exit_done: Arc<Notify>,
    pub(super) book: Arc<Mutex<Book>>,
    pub(super) events: Arc<Mutex<std::collections::VecDeque<ProcessEvent>>>,
    pub(super) event_notify: Arc<Notify>,
    pub(super) observer: Option<ProcessExitObserver>,
}

/// Spawns the background reader task that drains `process.events`, populates
/// the bounded host-side tail buffer, emits `StillRunning` (unless `daemon`),
/// and emits `Exited` when the process terminates.
pub(super) fn spawn_watcher(
    target: WatchTarget,
    mut process: Process,
    notification_timeout: Option<Duration>,
) -> tokio::task::AbortHandle {
    tokio::spawn(async move {
        let stall_deadline = notification_timeout
            .filter(|_| !target.daemon)
            .and_then(|span| tokio::time::Instant::now().checked_add(span));
        let stall = wait_stall(stall_deadline);
        tokio::pin!(stall);
        let mut stall_fired = false;
        let ending = loop {
            tokio::select! {
                event = process.events.recv() => {
                    let Some(event) = event else {
                        break Ending::Interrupted;
                    };
                    if let Some(ending) = handle_env_event(&target.state, event) {
                        break ending;
                    }
                }
                () = &mut stall, if !stall_fired => {
                    stall_fired = true;
                    emit_still_running(&target);
                }
            }
        };
        finalize_watcher(&target, ending);
    })
    .abort_handle()
}

async fn wait_stall(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[path = "watcher_tests.rs"]
mod tests;

fn handle_env_event(state: &Mutex<LiveState>, event: EnvEvent) -> Option<Ending> {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match event {
        EnvEvent::Output { data, .. } => {
            guard.tail.push(&data);
            guard.status_polls_since_event = 0;
            None
        }
        EnvEvent::Omitted { bytes } => {
            guard.tail.note_omitted(bytes);
            guard.status_polls_since_event = 0;
            None
        }
        EnvEvent::Ended { ending, .. } => Some(ending),
    }
}

fn emit_still_running(target: &WatchTarget) {
    let tail = {
        let mut guard = target
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.lifecycle.is_running() {
            return;
        }
        guard.status_polls_since_event = 0;
        render_tail(&guard.tail, EVENT_TAIL_BYTES)
    };
    let event = ProcessEvent::StillRunning {
        process_id: target.id,
        command_line: target.command_line.clone(),
        elapsed_ms: saturating_millis(target.started_at.elapsed()),
        output_tail: tail,
    };
    push_event(&target.events, &target.event_notify, event);
}

fn finalize_watcher(target: &WatchTarget, ending: Ending) {
    let elapsed_ms = saturating_millis(target.started_at.elapsed());
    let (exit_kind, tail) = {
        let mut guard = target
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ProcessLifecycle::Running { stop } = guard.lifecycle else {
            drop(guard);
            target.exit_done.notify_waiters();
            return;
        };
        let exit_kind = match stop {
            StopIntent::Kill => ProcessExitKind::Killed,
            StopIntent::Migrate => ProcessExitKind::Migrated,
            StopIntent::None => ProcessExitKind::Exited,
        };
        guard.lifecycle = ProcessLifecycle::Finished { ending, exit_kind };
        guard.status_polls_since_event = 0;
        (exit_kind, render_tail(&guard.tail, EVENT_TAIL_BYTES))
    };
    let event = ProcessEvent::Exited {
        process_id: target.id,
        command_line: target.command_line.clone(),
        daemon: target.daemon,
        exit_kind,
        exit_code: ending.exit_code(),
        ending,
        elapsed_ms,
        output_tail: tail,
    };
    // Told and moved under one lock, so a run that asks whether anything is
    // pending always finds the process or its exit.
    let mut book = target
        .book
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    push_event(&target.events, &target.event_notify, event);
    book.finish(target.id, ending, exit_kind, elapsed_ms);
    drop(book);
    completed(target.id, ending);
    if let Some(observer) = &target.observer {
        observer(target.daemon, exit_kind);
    }
    target.exit_done.notify_waiters();
}
