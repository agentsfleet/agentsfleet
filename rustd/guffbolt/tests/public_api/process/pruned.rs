//! A session killed to make room for another: the model waiting on its exit
//! is told once, by whichever side recorded the exit.

use std::sync::Arc;

use guffbolt::tools::process::sessions::{ProcessEvent as SessionEvent, ProcessExitKind};

use tracing::instrument::WithSubscriber as _;

use super::sessions::open_hanging;
use super::*;
use crate::logged::{Logged, warning};

/// Long enough, on the paused clock, for every other task to have run.
const SETTLED: Duration = Duration::from_secs(1);

#[tokio::test(start_paused = true)]
async fn a_session_killed_to_make_room_queues_one_killed_exit_event() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;

    let _slot = sessions.make_room(&fake).await;
    let event = tokio::time::timeout(SETTLED, sessions.next_event()).await;
    tokio::time::sleep(SETTLED).await;

    assert_eq!(*lock(&fake.killed), [1]);
    assert!(
        matches!(&event, Ok(SessionEvent::Exited {
            process_id, command_line, daemon: false, exit_kind: ProcessExitKind::Killed, ..
        }) if process_id.get() == 1 && command_line == "hang"),
        "the killed command's exit is queued: {event:?}"
    );
    assert_eq!(sessions.drain_events(), [], "and only once");
    let record = sessions.status(ProcessId::new(1), 0).expect("retained");
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Killed));
}

/// The environment says the command ended while its kill is still pending,
/// so its watcher records the exit and queues the event; the registry, which
/// finds the exit recorded, queues no second one.
#[tokio::test(start_paused = true)]
async fn a_session_that_ends_while_it_is_killed_to_make_room_queues_one_exit_event() {
    let observed = Arc::new(Notify::new());
    let fake = Fake {
        kill_observed: Some(Arc::clone(&observed)),
        ..Fake::default()
    };
    let sessions = Sessions::default().with_exit_observer(Arc::new(move |_daemon, _kind| {
        observed.notify_one();
    }));
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;

    let _slot = sessions.make_room(&fake).await;
    tokio::time::sleep(SETTLED).await;

    let events = sessions.drain_events();
    assert!(
        matches!(events.as_slice(), [SessionEvent::Exited {
            process_id, exit_kind: ProcessExitKind::Killed, exit_code: Some(137),
            ending: Ending::Signaled(9), ..
        }] if process_id.get() == 1),
        "{events:?}"
    );
}

/// A command still in its call's own wait is read by that call, which
/// answers how it ended: no event is queued beside the answer.
#[tokio::test(start_paused = true)]
async fn a_session_killed_to_make_room_before_it_backgrounded_queues_no_event() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    for _ in 0..SESSIONS_PER_RUN_MAX {
        let slot = sessions.make_room(&fake).await;
        let process = fake.spawn(&Spawn::program("hang")).await.expect("started");
        sessions.register_starting(slot, process.id, "hang", false, fake.edge_bytes());
    }

    let _slot = sessions.make_room(&fake).await;
    tokio::time::sleep(SETTLED).await;

    assert_eq!(*lock(&fake.killed), [1]);
    assert_eq!(sessions.drain_events(), []);
}

/// A run that ends tells no model: the sessions it kills are recorded, and
/// no event is queued for one the registry recorded itself.
#[tokio::test(start_paused = true)]
async fn a_run_end_close_queues_no_exit_event_for_a_session_it_kills() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, 2, false).await;

    let closed = sessions.close_all(&fake).await;
    tokio::time::sleep(SETTLED).await;

    assert_eq!(closed, 2);
    assert_eq!(sessions.drain_events(), []);
    let record = sessions.status(ProcessId::new(1), 0).expect("retained");
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Killed));
}

/// A command the environment would not kill may still be running, so the
/// model is not told it exited: it stays open, and the run's end tries again.
#[tokio::test(start_paused = true)]
async fn a_session_whose_kill_is_refused_stays_open_until_the_run_ends() {
    let fake = Fake {
        refuse_kill: Some(EnvErrorKind::Unavailable),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;

    let logged = Arc::new(Logged::default());
    let making = sessions.make_room(&fake);
    let slot = making.with_subscriber(Arc::clone(&logged)).await;
    tokio::time::sleep(SETTLED).await;

    let kept = warning([
        ("event", "exec_session_kill_refused"),
        ("session_id", "1"),
        ("error_code", "fake_kill_refused"),
        ("reason", "the test asked it to"),
    ]);
    assert_eq!(logged.take(), [kept], "the operator is told it may run on");
    assert_eq!(*lock(&fake.killed), [1], "it was asked to");
    assert_eq!(sessions.drain_events(), []);
    assert_eq!(sessions.is_running(ProcessId::new(1)), Some(true));
    let another = sessions.make_room(&fake).await;
    assert_eq!(*lock(&fake.killed), [1, 2], "the next asks another's place");
    drop((slot, another));
    let closed = sessions.close_all(&fake).await;
    assert_eq!(closed, SESSIONS_PER_RUN_MAX);
    assert_eq!(lock(&fake.killed).iter().filter(|id| **id == 1).count(), 2);
}

/// A command that ends by itself after a refused kill was not killed, and its
/// exit says so.
#[tokio::test(start_paused = true)]
async fn a_session_that_ends_after_its_kill_was_refused_exited_by_itself() {
    let fake = Fake {
        refuse_kill: Some(EnvErrorKind::Unavailable),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;
    let _slot = sessions.make_room(&fake).await;

    fake.end(1, Ending::Exited(0));
    tokio::time::sleep(SETTLED).await;

    let events = sessions.drain_events();
    assert!(
        matches!(events.as_slice(), [SessionEvent::Exited {
            process_id, exit_kind: ProcessExitKind::Exited, exit_code: Some(0), ..
        }] if process_id.get() == 1),
        "{events:?}"
    );
}

/// The environment no longer holds the command, which ended before its kill
/// arrived: its exit is told, though no ending ever came.
#[tokio::test(start_paused = true)]
async fn a_session_gone_before_it_is_killed_queues_its_exit_event() {
    let fake = Fake {
        refuse_kill: Some(EnvErrorKind::UnknownProcess),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;

    let _slot = sessions.make_room(&fake).await;
    tokio::time::sleep(SETTLED).await;

    let events = sessions.drain_events();
    assert!(
        matches!(events.as_slice(), [SessionEvent::Exited { process_id, .. }]
            if process_id.get() == 1),
        "{events:?}"
    );
    assert_eq!(sessions.is_running(ProcessId::new(1)), Some(false));
}

/// A call dropped while it waits for a kill to be answered leaves the command
/// in the table, so the run's end still ends it. Nobody heard that it ended, so
/// it keeps its place, and the next call asks for another's.
#[tokio::test(start_paused = true)]
async fn a_call_dropped_while_it_makes_room_leaves_the_command_to_the_runs_end() {
    let fake = Fake {
        kill_observed: Some(Arc::new(Notify::new())),
        leave_killed_open: true,
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;

    let waited = Duration::from_millis(1);
    let dropped = tokio::time::timeout(waited, sessions.make_room(&fake)).await;

    assert!(dropped.is_err(), "the kill was still pending");
    assert_eq!(*lock(&fake.killed), [1]);
    assert_eq!(sessions.is_running(ProcessId::new(1)), Some(true));
    assert_eq!(sessions.list().len(), SESSIONS_PER_RUN_MAX);
    let _dropped = tokio::time::timeout(waited, sessions.make_room(&fake)).await;
    assert_eq!(*lock(&fake.killed), [1, 2]);
}

/// A command being killed has given its place up already, so a call that finds
/// one more place free kills no second command.
#[tokio::test(start_paused = true)]
async fn a_place_freed_while_a_command_is_being_killed_needs_no_second_kill() {
    let fake = Fake {
        kill_observed: Some(Arc::new(Notify::new())),
        leave_killed_open: true,
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;
    let waited = Duration::from_millis(1);
    let mut first = std::pin::pin!(sessions.make_room(&fake));
    let pending = tokio::time::timeout(waited, first.as_mut()).await;
    assert!(pending.is_err(), "the first kill is still pending");

    fake.end(5, Ending::Exited(0));
    let _ended = sessions.next_event().await;
    let second = tokio::time::timeout(waited, sessions.make_room(&fake)).await;

    assert!(second.is_ok(), "a place was free");
    assert_eq!(*lock(&fake.killed), [1]);
}
