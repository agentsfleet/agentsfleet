//! The run's `Sessions`: capacity pruning, daemon quiescence, and `close_all`.

use super::*;

/// Opens `count` hanging background sessions on `fake`, ids 1 to `count`.
async fn open_hanging(sessions: &Sessions, fake: &Fake, count: usize, daemon: bool) {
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
        refuse_kill: true,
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
