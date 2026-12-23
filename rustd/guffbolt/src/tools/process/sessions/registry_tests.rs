//! The registry's view between a watcher's exit and its history update.

#![expect(
    clippy::expect_used,
    reason = "a missing fixture entry must fail the test"
)]

use super::*;
use crate::tools::LocalEnv;
use crate::tools::env::Ending;

/// Records that `id`, still in the open table, exited with `code`: what its
/// watcher saw and has not moved to the history yet.
fn exited(book: &Book, id: ProcessId, code: i32) {
    let entry = book.open.get(&id).expect("registered process");
    let mut state = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.lifecycle = ProcessLifecycle::Finished {
        ending: Ending::Exited(code),
        exit_kind: ProcessExitKind::Exited,
    };
}

#[test]
fn capacity_pruning_prefers_an_unprotected_process_that_has_already_finished() {
    let sessions = Sessions::default();
    for raw in 1..=10 {
        sessions.register_starting(Slot(None), ProcessId::new(raw), "job", false, 1024);
    }
    let mut book = sessions.lock_book();
    let id = ProcessId::new(2);
    exited(&book, id, 0);

    let finished = book.prune_candidate(SESSIONS_PER_RUN_MAX);
    let oldest = book.prune_candidate(SESSIONS_PER_RUN_MAX);

    assert!(
        matches!(&finished, Some((process, Some(_entry))) if *process == id),
        "one that ended leaves the table at once: {finished:?}"
    );
    assert!(
        matches!(&oldest, Some((process, None)) if *process == ProcessId::new(1)),
        "one that runs stays until its kill is answered: {oldest:?}"
    );
    assert!(
        book.prune_candidate(SESSIONS_PER_RUN_MAX).is_none(),
        "every remaining process is protected"
    );
}

/// A process that ended by itself needs no kill to give its place up, and
/// neither a late kill nor the new process changes how it is said to have ended.
#[tokio::test]
async fn a_process_that_ended_makes_room_and_keeps_how_it_ended() -> std::io::Result<()> {
    let env = LocalEnv::new(".")?;
    let sessions = Sessions::new(1);
    let id = ProcessId::new(1);
    sessions.register_starting(Slot(None), id, "job", false, 1024);
    exited(&sessions.lock_book(), id, 3);

    let killed = sessions.lock_book().stop_as(id, StopIntent::Kill);
    let _room = sessions.make_room(&env).await;

    assert!(!killed, "nothing runs to be killed");
    assert!(sessions.lock_book().open.is_empty(), "its place is free");
    let record = sessions.status(id, 0).expect("kept in the history");
    let ended = (record.running, record.exit_code, record.exit_kind);
    assert_eq!(ended, (false, Some(3), Some(ProcessExitKind::Exited)));
    Ok(())
}

#[test]
fn a_forced_exit_only_publishes_a_notice_for_a_job_that_already_backgrounded() {
    let notified = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&notified);
    let observer: ProcessExitObserver = Arc::new(move |daemon, kind| {
        captured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((daemon, kind));
    });
    let with_callback = Sessions::default().with_exit_observer(observer);
    let without_callback = Sessions::default();
    for (raw, sessions, backgrounded) in [
        (1, &with_callback, true),
        (2, &without_callback, false),
        (3, &without_callback, true),
    ] {
        let id = ProcessId::new(raw);
        sessions.register_starting(Slot(None), id, "job", false, 1024);
        sessions
            .lock_book()
            .open
            .get_mut(&id)
            .expect("registered entry")
            .backgrounded = backgrounded;

        sessions.force_finish(id, Ending::Signaled(9), ProcessExitKind::Killed);
        sessions.force_finish(id, Ending::Exited(0), ProcessExitKind::Exited);

        let retained = sessions.status(id, 0).expect("retained exit");
        assert_eq!(retained.exit_kind, Some(ProcessExitKind::Killed));
        assert_eq!(retained.exit_code, Some(137));
        assert_eq!(sessions.drain_events().len(), usize::from(backgrounded));
    }
    assert_eq!(
        *notified.lock().unwrap_or_else(PoisonError::into_inner),
        [(false, ProcessExitKind::Killed)]
    );
}

#[test]
fn a_recorded_exit_in_the_open_table_keeps_its_kind_during_a_concurrent_kill() {
    let sessions = Sessions::new(12);
    let id = ProcessId::new(1);
    sessions.register_starting(Slot(None), id, "private command", false, 1024);
    sessions
        .lock_book()
        .open
        .get_mut(&id)
        .expect("registered entry")
        .backgrounded = true;
    let live = sessions.list();
    let live = live.first().expect("open record");
    assert!(live.running);
    assert_eq!(live.exit_code, None);
    assert_eq!(live.exit_kind, None);
    assert_eq!(
        sessions
            .status(id, 32)
            .expect("running status")
            .status_polls_since_event,
        1
    );
    assert!(
        sessions.mark_kill_requested(id).is_some(),
        "a live process can be marked"
    );
    assert!(sessions.mark_kill_requested(ProcessId::new(99)).is_none());
    let mut book = sessions.lock_book();
    let entry = book.open.get_mut(&id).expect("registered entry");
    let mut state = entry.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.lifecycle = ProcessLifecycle::Finished {
        ending: Ending::Exited(21),
        exit_kind: ProcessExitKind::Exited,
    };
    state.status_polls_since_event = 0;
    drop(state);
    drop(book);

    let listed = sessions.list();
    let record = listed.first().expect("still in the open table");
    assert!(!record.running);
    assert_eq!(record.exit_code, Some(21));
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Exited));
    let status = sessions
        .status(id, 32)
        .expect("status before history transfer");
    assert_eq!(status.status_polls_since_event, 0);
    assert!(sessions.mark_kill_requested(id).is_none());

    sessions.force_finish(id, Ending::Signaled(9), ProcessExitKind::Killed);

    let retained = sessions.status(id, 32).expect("transferred to history");
    assert_eq!(retained.exit_code, Some(21));
    assert_eq!(retained.exit_kind, Some(ProcessExitKind::Exited));
    assert_eq!(sessions.drain_events(), []);
    assert_eq!(format!("{sessions:?}"), "Sessions { max: 12, .. }");
}

/// A registry smaller than the count protected still has a place to give, or a
/// full one would open past its size.
#[test]
fn a_registry_smaller_than_the_protected_count_gives_up_its_oldest() {
    let sessions = Sessions::new(2);
    for raw in 1..=2 {
        sessions.register_starting(Slot(None), ProcessId::new(raw), "job", false, 1024);
    }

    let given = sessions.lock_book().prune_candidate(2);

    assert!(
        matches!(&given, Some((process, None)) if *process == ProcessId::new(1)),
        "{given:?}"
    );
}
