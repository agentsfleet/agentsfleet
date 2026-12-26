//! The kill a process's events queue when their reader leaves before its end.

use std::sync::Arc;

use tokio::sync::mpsc;

use super::{CallIds, kill_on_abandon};
use crate::api::ProcessId;

/// The process whose reader left.
const PROCESS: u64 = 7;

#[test]
fn a_hook_whose_client_is_gone_sends_nothing() {
    let (kills, mut queue) = mpsc::unbounded_channel();
    let hook = kill_on_abandon(
        kills.downgrade(),
        Arc::new(CallIds::default()),
        ProcessId::new(PROCESS),
    );
    drop(kills);

    hook();

    assert!(
        queue.try_recv().is_err(),
        "closing the connection ended the process; no kill is queued"
    );
}

#[test]
fn abandon_kills_are_never_dropped_by_a_busy_backlog() {
    let ids = Arc::new(CallIds::default());
    let (kills, mut queue) = mpsc::unbounded_channel();
    for offset in 0..80 {
        let hook = kill_on_abandon(
            kills.downgrade(),
            Arc::clone(&ids),
            ProcessId::new(PROCESS + offset),
        );
        hook();
    }
    let mut received = 0;
    while queue.try_recv().is_ok() {
        received += 1;
    }
    assert_eq!(received, 80);
}
