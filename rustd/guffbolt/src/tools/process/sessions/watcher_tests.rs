//! Notifications that race with the registry finishing a process.

use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;

use super::*;
use crate::tools::env::Stream;
use crate::tools::process::sessions::tail::TailBuffer;

fn target(
    lifecycle: ProcessLifecycle,
    daemon: bool,
    observer: Option<ProcessExitObserver>,
) -> WatchTarget {
    WatchTarget {
        id: ProcessId::new(1),
        command_line: "job".into(),
        daemon,
        started_at: Instant::now(),
        state: Arc::new(Mutex::new(LiveState {
            tail: TailBuffer::new(1024),
            lifecycle,
            status_polls_since_event: 0,
        })),
        exit_done: Arc::default(),
        book: Arc::default(),
        events: Arc::default(),
        event_notify: Arc::default(),
        observer,
    }
}

#[test]
fn a_watcher_suppresses_a_late_stall_and_exit_after_the_registry_records_an_exit() {
    let observed = Arc::new(AtomicUsize::new(0));
    let observed_by_callback = Arc::clone(&observed);
    let target = target(
        ProcessLifecycle::Finished {
            ending: Ending::Signaled(9),
            exit_kind: ProcessExitKind::Killed,
        },
        false,
        Some(Arc::new(move |_, _| {
            observed_by_callback.fetch_add(1, Ordering::Relaxed);
        })),
    );

    emit_still_running(&target);
    finalize_watcher(&target, Ending::Exited(0));

    let events = target
        .events
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(*events, []);
    assert_eq!(observed.load(Ordering::Relaxed), 0);
    let state = target
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(matches!(
        state.lifecycle,
        ProcessLifecycle::Finished {
            ending: Ending::Signaled(9),
            exit_kind: ProcessExitKind::Killed,
        }
    ));
}

#[test]
fn a_watcher_preserves_the_output_tail_and_the_stop_intent_in_its_exit_notice() {
    let cases = [
        (StopIntent::None, ProcessExitKind::Exited),
        (StopIntent::Kill, ProcessExitKind::Killed),
        (StopIntent::Migrate, ProcessExitKind::Migrated),
    ];
    for (stop, kind) in cases {
        let daemon = stop == StopIntent::Migrate;
        let observed = Arc::new(AtomicUsize::new(0));
        let observed_by_callback = Arc::clone(&observed);
        let callback: ProcessExitObserver = Arc::new(move |reported_daemon, exit_kind| {
            assert_eq!(reported_daemon, daemon);
            assert_eq!(exit_kind, kind);
            observed_by_callback.fetch_add(1, Ordering::Relaxed);
        });
        let target = target(
            ProcessLifecycle::Running { stop },
            daemon,
            daemon.then_some(callback),
        );
        let first = handle_env_event(
            &target.state,
            EnvEvent::Output {
                data: Bytes::from_static(b"tail"),
                stream: Stream::Stdout,
            },
        );
        assert_eq!(first, None);
        assert_eq!(
            handle_env_event(&target.state, EnvEvent::Omitted { bytes: 4 }),
            None
        );
        if !daemon {
            emit_still_running(&target);
        }

        finalize_watcher(&target, Ending::Signaled(9));

        let mut events = target
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !daemon {
            assert!(
                matches!(events.pop_front(), Some(ProcessEvent::StillRunning { output_tail, .. })
                if output_tail == "... 4 earlier bytes omitted ...\ntail")
            );
        }
        assert!(
            matches!(events.pop_front(), Some(ProcessEvent::Exited { daemon: reported_daemon,
            exit_kind, exit_code: Some(137), output_tail, .. }) if reported_daemon == daemon && exit_kind == kind
            && output_tail == "... 4 earlier bytes omitted ...\ntail")
        );
        assert_eq!(events.pop_front(), None);
        assert_eq!(observed.load(Ordering::Relaxed), usize::from(daemon));
    }
}

/// A run ends once nothing is pending. A process that left the table before its
/// exit was queued would let one end between the two, the exit never told.
#[test]
fn an_exit_is_queued_before_anyone_can_see_the_process_gone() {
    let running = ProcessLifecycle::Running {
        stop: StopIntent::None,
    };
    let mut target = target(running, false, None);
    let events = Arc::clone(&target.events);
    let queued = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&queued);
    target.observer = Some(Arc::new(move |_, _| {
        let events = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.store(events.len(), Ordering::Relaxed);
    }));

    finalize_watcher(&target, Ending::Exited(0));

    assert_eq!(queued.load(Ordering::Relaxed), 1);
}
