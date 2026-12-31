//! A late request from a previous runner stream must leave work available.
use af_core::clock;
use af_crypto::entropy::Entropy;
use afd_fleet::run::Runs;
use afd_runner::{Runners, capacity::authority::Decision};

fn allowed<T>(decision: Decision<T>) -> Option<T> {
    match decision {
        Decision::Allowed(value) => Some(value),
        Decision::Refused(_) => None,
    }
}

// Value: protects=a superseded stream cannot acquire a fresh ticket;
// fails_when=a late claim still passes using the reused connection ID;
// seam=two confirmed openings on the same host and a ready turn.
pub(super) async fn check_reused_connection(
    database: &afd_db::Db,
    bus: &afd_bus::Handle,
    enrolled: &afd_runner::Enrolled,
) {
    let hosts = Runners::new(database.clone(), Entropy::new());
    let runner = &enrolled.runner_id;
    let digest = enrolled.token.digest().clone();
    let first = allowed(
        hosts
            .acquire_connection(runner, digest.clone(), None, clock::now())
            .await
            .expect("first stream"),
    )
    .expect("expected first stream");
    let second = allowed(
        hosts
            .acquire_connection(runner, digest, Some(first.connection()), clock::now())
            .await
            .expect("resume"),
    )
    .expect("expected resumed stream");
    assert_eq!(first.connection(), second.connection());
    assert_ne!(first.initial_revision(), second.initial_revision());
    let old = Runs::new(database.clone(), bus.clone(), Entropy::new()).for_connection(first);
    assert!(old.select(runner, &[]).await.expect("old claim").is_none());
}

pub(super) async fn check_empty_pass(
    connection: &mut super::RunnerConnection,
    database: &afd_db::Db,
    turn: &af_core::id::Uuid7,
    next: i64,
) {
    // The outstanding assignment consumed the last credit. Losing a writer
    // during an empty pass must leave that already delivered attempt alone.
    connection
        .assign_without_writers()
        .await
        .expect("no credit");
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.runs WHERE turn_id = $1 AND fencing_token = $2 AND settled_at IS NULL",
    )
    .bind(turn)
    .bind(next)
    .fetch_one(&mut *database.acquire().await.expect("pool"))
    .await
    .expect("worker still owns the handed-off run");
    assert_eq!(remaining, 1);
}
