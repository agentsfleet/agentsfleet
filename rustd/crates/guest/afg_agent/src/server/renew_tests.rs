//! A renewal behind a save's walk: it waits on the blocking pool, and the
//! session goes on answering.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the agent"
)]

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use super::super::super::files::Workspace;
use super::super::super::launch::Inherit;
use super::super::Session;
use af_guest_wire::Sizes;
use af_guest_wire::protocol::{METHOD_RENEW, RenewParams, RenewedWorkspace, request};

/// How long the walk standing in below holds its record when nothing lets it
/// go: long enough to tell a session that waited for it from one that did not.
const HELD: Duration = Duration::from_secs(3);

/// A save's walk holds the record of what was touched for as long as it
/// reads, and a renewal marks that record. The mark waits for the walk on the
/// blocking pool: the session's one thread is back at once, and it is the
/// test, here, that lets the walk go.
#[tokio::test]
async fn a_renewal_behind_a_walk_waits_off_the_sessions_thread() {
    let root = tempfile::tempdir().unwrap();
    let (outbound, mut answers) = mpsc::unbounded_channel();
    let (output, _events) = mpsc::channel(1);
    let mut session = Session::new(
        Arc::new(Workspace::open(root.path()).unwrap()),
        Arc::new(Inherit),
        None,
        None,
        outbound,
        output,
        Sizes::DEFAULT,
    );
    let record = Arc::clone(&session.quiesces);
    let (holding, held) = std::sync::mpsc::channel();
    let (let_go, waited) = std::sync::mpsc::channel::<()>();
    let walk = std::thread::spawn(move || {
        let _record = record.lock().unwrap();
        holding.send(()).unwrap();
        waited.recv_timeout(HELD).is_ok()
    });
    held.recv().unwrap();
    let emptied = RenewParams {
        workspace: RenewedWorkspace::Emptied,
    };

    session.dispatch(&request(1, METHOD_RENEW, &emptied).unwrap());
    let answered_behind_the_walk = answers.try_recv().is_ok();
    let _walk_gone = let_go.send(());
    let let_go_by_the_test = walk.join().unwrap();
    let served = session.calls.join_next().await.unwrap();
    session.reaped(served);

    assert!(let_go_by_the_test, "the session did not wait for the walk");
    assert!(
        !answered_behind_the_walk,
        "the renewal waits for the record"
    );
    let answer: serde_json::Value = serde_json::from_slice(&answers.try_recv().unwrap()).unwrap();
    assert_eq!(
        answer.pointer("/error/message"),
        Some(&serde_json::json!(
            "this guest agent builds no inner environment"
        )),
        "{answer}"
    );
}
