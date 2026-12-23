//! `close_all` dropped while an environment has not answered a kill.

use std::sync::Arc;

use super::sessions::open_hanging;
use super::*;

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

/// A process that ends while its kill is awaited is moved out by its watcher, so
/// a close dropped then leaves nothing behind that a run would wait for.
#[tokio::test(start_paused = true)]
async fn a_process_that_ends_during_a_dropped_close_is_not_left_open() {
    let slow = Fake {
        kill_observed: Some(Arc::default()),
        ..Fake::default()
    };
    let sessions = Sessions::default();
    open_hanging(&sessions, &slow, 1, false).await;

    let mut closing = Box::pin(sessions.close_all(&slow));
    assert!(futures_util::poll!(closing.as_mut()).is_pending());
    let told = tokio::time::timeout(Duration::from_millis(500), sessions.next_event()).await;
    drop(closing);

    assert!(told.is_ok(), "its end is told");
    assert!(!sessions.has_pending_work());
    assert!(sessions.is_quiescent());
}
