//! The run's `Sessions`: capacity pruning, daemon quiescence, and `close_all`.

use std::sync::Arc;

use super::*;
use guffbolt::tools::process::sessions::{ProcessEvent as SessionEvent, ProcessExitKind};

/// Opens `count` hanging background sessions on `fake`, ids 1 to `count`.
pub(super) async fn open_hanging(sessions: &Sessions, fake: &Fake, count: usize, daemon: bool) {
    for _ in 0..count {
        let slot = sessions.make_room(fake).await;
        let process = fake
            .spawn(&Spawn::program("hang"))
            .await
            .expect("the fake starts it");
        let id = process.id;
        sessions.register_starting(slot, id, "hang", daemon, fake.edge_bytes());
        sessions.promote_background(id, process, b"", None);
    }
}

#[tokio::test]
async fn at_the_cap_the_least_recently_used_running_session_is_killed() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, SESSIONS_PER_RUN_MAX, false).await;
    let _used_1 = sessions.status(ProcessId::new(1), 64).expect("open");
    let _used_2 = sessions.status(ProcessId::new(2), 64).expect("open");

    let _slot = sessions.make_room(&fake).await;

    assert_eq!(*lock(&fake.killed), [3]);
    assert_eq!(sessions.is_running(ProcessId::new(3)), Some(false));
    assert_eq!(sessions.is_running(ProcessId::new(1)), Some(true));
}

#[tokio::test]
async fn close_all_kills_running_sessions_and_skips_already_exited() {
    let fake = Fake {
        refuse_kill: Some(EnvErrorKind::Unavailable),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, 3, false).await;
    fake.end(2, Ending::Exited(0));
    let _ = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .expect("process 2 exited");

    let running = sessions.close_all(&fake).await;

    assert_eq!(running, 2);
    assert_eq!(*lock(&fake.killed), [1, 3]);
    assert!(sessions.is_quiescent());
    assert_eq!(sessions.close_all(&fake).await, 0, "nothing is left");
}

#[tokio::test]
async fn dropped_slot_is_freed_and_daemons_allow_quiescence() {
    let fake = Fake::default();
    let sessions = Sessions::default();

    let slot = sessions.make_room(&fake).await;
    assert!(!sessions.is_quiescent());
    drop(slot);
    assert!(sessions.is_quiescent());

    open_hanging(&sessions, &fake, 1, true).await;
    assert!(sessions.is_quiescent(), "daemons do not block checkpoints");
    assert_eq!(sessions.running_daemons().len(), 1);
    assert_eq!(sessions.close_all(&fake).await, 1);
    assert_eq!(sessions.running_daemons(), []);
}

#[tokio::test(start_paused = true)]
async fn process_history_caps_exit_events_and_retains_the_newest_statuses_in_order() {
    let fake = Fake::default();
    let sessions = Sessions::default();

    for id in 1..=1025 {
        open_hanging(&sessions, &fake, 1, false).await;
        fake.end(id, Ending::Exited(0));
        tokio::time::timeout(Duration::from_secs(1), async {
            while sessions.is_running(ProcessId::new(id)) == Some(true) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the watcher records the exit without draining its event");
    }

    let events = sessions.drain_events();
    assert_eq!(events.len(), 1024);
    assert!(
        matches!(events.first(), Some(SessionEvent::Exited { process_id, .. }) if process_id.get() == 2)
    );
    assert!(
        matches!(events.last(), Some(SessionEvent::Exited { process_id, .. }) if process_id.get() == 1025)
    );
    let listed = sessions.list();
    assert_eq!(listed.len(), 256);
    assert_eq!(
        listed.first().map(|entry| entry.process_id.get()),
        Some(770)
    );
    assert_eq!(
        listed.last().map(|entry| entry.process_id.get()),
        Some(1025)
    );
    assert!(sessions.status(ProcessId::new(769), 32).is_none());
    assert!(!sessions.has_pending_work());
}

#[tokio::test(start_paused = true)]
async fn background_process_keeps_the_latest_bytes_and_counts_evictions() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let slot = sessions.make_room(&fake).await;
    let process = fake.spawn(&Spawn::program("job")).await.expect("started");
    let id = process.id;
    sessions.register_starting(slot, id, "job", false, 1024);
    sessions.promote_background(id, process, b"old", None);

    let head = Bytes::from(vec![b'a'; 1100]);
    let rest = Bytes::copy_from_slice(b"done");
    fake.output(id.get(), Stream::Stdout, head);
    fake.output(id.get(), Stream::Stderr, rest);
    fake.end(id.get(), Ending::Exited(0));
    let event = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .expect("exit notification");

    let expected_tail = format!("... 83 earlier bytes omitted ...\n{}done", "a".repeat(1020));
    assert!(
        matches!(event, SessionEvent::Exited { process_id, output_tail, .. }
        if process_id == id && output_tail == expected_tail)
    );
    let shown = sessions.status(id, 6).expect("retained status");
    assert_eq!(
        shown.output_tail,
        "... 1101 earlier bytes omitted ...\naadone"
    );
    assert_eq!(shown.exit_kind, Some(ProcessExitKind::Exited));
}

#[tokio::test(start_paused = true)]
async fn forcing_an_exit_before_promotion_keeps_the_record_without_a_background_notice() {
    let fake = Fake::default();
    let sessions = Sessions::new(12);
    let slot = sessions.make_room(&fake).await;
    let process = fake.spawn(&Spawn::program("job")).await.expect("started");
    let id = process.id;
    sessions.register_starting(slot, id, "job", false, 1024);
    assert_eq!(sessions.list(), [], "the inline wait is still in progress");

    sessions.force_finish(id, Ending::Signaled(9), ProcessExitKind::Killed);
    sessions.force_finish(id, Ending::Exited(0), ProcessExitKind::Exited);
    assert!(sessions.mark_kill_requested(id).is_none());
    sessions.promote_background(id, process, b"too late", None);

    let finished = sessions.status(id, 32).expect("the first exit is retained");
    assert_eq!(finished.exit_kind, Some(ProcessExitKind::Killed));
    assert_eq!(finished.exit_code, Some(137));
    assert_eq!(finished.output_tail, "");
    assert_eq!(sessions.drain_started(), []);
    assert_eq!(sessions.drain_events(), []);
}

#[tokio::test(start_paused = true)]
async fn a_live_status_with_a_zero_byte_limit_only_reports_omitted_bytes() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    let slot = sessions.make_room(&fake).await;
    let process = fake.spawn(&Spawn::program("job")).await.expect("started");
    let id = process.id;
    sessions.register_starting(slot, id, "job", false, 1024);
    sessions.promote_background(id, process, b"hello", None);

    let status = sessions.status(id, 0).expect("live status");

    assert!(status.running);
    assert_eq!(status.output_tail, "... 5 earlier bytes omitted ...");
    sessions.force_finish(id, Ending::Signaled(9), ProcessExitKind::Killed);
    assert!(
        matches!(sessions.drain_events().as_slice(), [SessionEvent::Exited {
        process_id, output_tail, exit_kind: ProcessExitKind::Killed, ..
    }] if *process_id == id && output_tail == "hello")
    );
    assert!(sessions.is_quiescent());
}

#[tokio::test(start_paused = true)]
async fn run_end_records_a_daemon_migration_and_drains_the_start_notice_once() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, 1, true).await;
    let id = ProcessId::new(1);

    let started = sessions.drain_started();
    assert_eq!(started.len(), 1);
    let notice = started.first().expect("a start notice");
    assert_eq!(notice.process_id, id);
    assert_eq!(notice.command_line, "hang");
    assert!(notice.daemon);
    assert_eq!(sessions.drain_started(), []);

    assert_eq!(sessions.close_all(&fake).await, 1);
    let record = sessions.status(id, 16).expect("retained status");
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Migrated));
    assert_eq!(ProcessExitKind::Migrated.as_str(), "migrated");
    assert!(record.daemon);
    assert!(!record.running);
    assert_eq!(*lock(&fake.killed), [1]);
    assert_eq!(sessions.running_daemons(), []);
}

#[tokio::test(start_paused = true)]
async fn run_end_retains_the_daemon_status_when_its_exit_arrives_during_kill() {
    let observed = Arc::new(Notify::new());
    let fake = Fake {
        kill_observed: Some(Arc::clone(&observed)),
        ..Fake::default()
    };
    let sessions = Sessions::default().with_exit_observer(Arc::new(move |daemon, kind| {
        assert!(daemon);
        assert_eq!(kind, ProcessExitKind::Migrated);
        observed.notify_one();
    }));
    open_hanging(&sessions, &fake, 1, true).await;

    assert_eq!(sessions.close_all(&fake).await, 1);

    let events = sessions.drain_events();
    assert!(matches!(
        events.as_slice(),
        [SessionEvent::Exited {
            exit_kind: ProcessExitKind::Migrated,
            exit_code: Some(137),
            daemon: true,
            ..
        }]
    ));
    let record = sessions
        .status(ProcessId::new(1), 32)
        .expect("finished daemon retained");
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Migrated));
    assert_eq!(record.exit_code, Some(137));
    assert_eq!(*lock(&fake.killed), [1]);
}

#[tokio::test(start_paused = true)]
async fn run_end_keeps_a_second_job_that_finishes_while_the_first_is_being_killed() {
    let first_can_return = Arc::new(Notify::new());
    let fake = Fake {
        leave_killed_open: true,
        kill_observed: Some(Arc::clone(&first_can_return)),
        ..Fake::default()
    };
    let sessions = Sessions::default().with_exit_observer(Arc::new(move |_daemon, _kind| {
        first_can_return.notify_one();
    }));
    open_hanging(&sessions, &fake, 2, false).await;

    let (closed, ()) = tokio::join!(sessions.close_all(&fake), async {
        assert_eq!(
            *lock(&fake.killed),
            [1],
            "closing is waiting for the first job"
        );
        fake.end(2, Ending::Exited(21));
    });

    assert_eq!(closed, 1);
    assert_eq!(*lock(&fake.killed), [1]);
    let second = sessions
        .status(ProcessId::new(2), 32)
        .expect("second job retained");
    assert_eq!(second.exit_kind, Some(ProcessExitKind::Exited));
    assert_eq!(second.exit_code, Some(21));
}

#[tokio::test(start_paused = true)]
async fn background_process_reports_an_interrupted_stream_and_accounts_for_upstream_omissions() {
    let fake = Fake::default();
    let sessions = Sessions::default();
    open_hanging(&sessions, &fake, 1, false).await;
    let id = ProcessId::new(1);
    let feed = lock(&fake.feeds).remove(&id.get()).expect("process feed");
    feed.output(Stream::Stdout, Bytes::from(vec![b'x'; 3 * EDGE_BYTES]));
    feed.output(Stream::Stderr, Bytes::from_static(b"last"));
    drop(feed);

    let event = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .expect("exit notification");
    let notice = guffbolt::format_process_event(&event);
    assert!(notice.contains("daemon=false exit_kind=exited exit_code=none"));
    assert!(
        matches!(event, SessionEvent::Exited { process_id, ending: Ending::Interrupted, exit_code: None, .. }
        if process_id == id)
    );
    let record = sessions.status(id, 8).expect("retained status");
    let dropped = 3 * EDGE_BYTES - 4;
    assert_eq!(
        record.output_tail,
        format!("... {dropped} earlier bytes omitted ...\nxxxxlast")
    );
    assert_eq!(record.exit_kind, Some(ProcessExitKind::Exited));
    assert!(sessions.is_quiescent());
}

/// A run that ends is itself often on a deadline, so a close cut short leaves
/// the process it was ending, and those it did not reach, for the next close.
#[tokio::test(start_paused = true)]
async fn a_close_cut_short_leaves_every_unanswered_process_for_the_next() {
    let slow = Fake {
        leave_killed_open: true,
        kill_observed: Some(Arc::default()),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &slow, 3, false).await;

    let mut closing = Box::pin(sessions.close_all(&slow));
    assert!(futures_util::poll!(closing.as_mut()).is_pending());
    drop(closing);
    let quick = Fake::default();
    let running = sessions.close_all(&quick).await;

    assert_eq!(*lock(&slow.killed), [1]);
    assert_eq!((running, &*lock(&quick.killed)), (3, &vec![1, 2, 3]));
    assert_eq!(sessions.is_running(ProcessId::new(1)), Some(false));
    assert!(sessions.is_quiescent());
}
