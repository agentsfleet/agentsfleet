//! A checkout never sends a pre-acquire ping, even after a connection sat idle.
//!
//! `test_before_acquire(false)` hands idle connections straight to callers
//! without an extra Postgres `Sync` round-trip. A backend terminated while idle
//! fails one statement with `is_connection_lost`, sqlx discards the dead
//! connection, and the next checkout dials a fresh backend cleanly. Explicit
//! readiness checks still call `Db::ping()`.
//!
//! Named `test_integration_*`; `make test-integration` runs them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::{Duration, Instant};

use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::TestDatabase;

/// Longer than the removed 1 s idle-ping threshold, with margin so scheduler
/// jitter cannot shorten the idle interval below it.
const IDLE_PAST_FORMER_WINDOW: Duration = Duration::from_millis(1_200);

/// How long returning a connection to the idle queue may take before failing.
const RELEASE_PATIENCE: Duration = Duration::from_secs(5);

/// A pool of one connection, so every checkout reuses the same backend until
/// one is lost.
async fn pool_of_one(database: &TestDatabase) -> Db {
    database
        .open(
            DbRole::Api,
            &[
                ("DATABASE_POOL_SIZE_API", "1"),
                ("DATABASE_MIN_POOL_SIZE_API", "0"),
            ],
        )
        .await
}

/// The backend serving the pool's one connection, once it sits idle again.
///
/// sqlx returns dropped connections to the idle list asynchronously. Killing
/// the backend before it reaches the idle queue would let the return path
/// discard it instead of proving checkout skips pre-acquire pings.
async fn idle_backend(db: &Db) -> i32 {
    let pid: i32 = {
        let mut connection = db.acquire().await.expect("the pool hands out its one");
        sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *connection)
            .await
            .expect("the backend answers")
    };
    let deadline = Instant::now() + RELEASE_PATIENCE;
    while db.snapshot().is_none_or(|pool| pool.idle == 0) {
        assert!(
            Instant::now() < deadline,
            "the connection never went back idle"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    pid
}

/// Terminates `pid` from outside the pool, and waits until it has gone.
async fn terminate(database: &TestDatabase, pid: i32) {
    let observer = database.open(DbRole::Default, &[]).await;
    let gone: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1, 5000)")
        .bind(pid)
        .fetch_one(&mut *observer.acquire().await.expect("an observer connection"))
        .await
        .expect("the terminate answers");
    assert!(gone, "backend {pid} did not exit inside five seconds");
    observer.close().await;
}

/// One statement on a fresh checkout, returning the backend that ran it.
async fn statement(db: &Db) -> Result<i32, sqlx::Error> {
    let mut connection = db.acquire().await.expect("the pool hands out a connection");
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *connection)
        .await
}

// Value: protects=an idle connection past 1.2 s is handed out with no
// pre-acquire ping, dead backends fail one statement and are replaced on the
// next checkout, and back-to-back checkouts stay on the live backend;
// fails_when=a before_acquire or test_before_acquire ping is re-introduced,
// which would detect the terminated backend before returning it and succeed on
// the first statement; why_new=idle checkout probes were removed; seam=none;
// no_claim=which error text sqlx reports for a dead socket.
#[tokio::test(flavor = "multi_thread")]
async fn idle_connection_skips_checkout_ping_and_recovers_after_backend_loss() {
    let database = TestDatabase::shared();
    let db = pool_of_one(&database).await;
    let lost = idle_backend(&db).await;
    let before = db.acquires();

    terminate(&database, lost).await;
    tokio::time::sleep(IDLE_PAST_FORMER_WINDOW).await;

    let first = statement(&db).await;
    assert!(
        first
            .as_ref()
            .err()
            .is_some_and(afd_db::error::is_connection_lost),
        "an idle checkout must not pre-ping, so the terminated backend fails the first statement: {first:?}"
    );

    let replaced = statement(&db)
        .await
        .expect("sqlx discarded the dead connection and the next checkout dials fresh");
    assert_ne!(replaced, lost, "the dead connection was discarded");

    for _ in 0..100 {
        let pid = statement(&db)
            .await
            .expect("back-to-back checkouts reuse the live connection cleanly");
        assert_eq!(pid, replaced);
    }

    assert_eq!(
        db.acquires() - before,
        102,
        "1 untested dead checkout + 1 fresh dial + 100 busy checkouts"
    );
    db.close().await;
}

// Value: protects=explicit Db::ping (used by /readyz) still verifies live
// connectivity and a healthy idle connection is reused without reconnecting;
// fails_when=removing idle checkout probes breaks Db::ping or drops idle
// connections; why_new=guards Db::ping beside test_before_acquire(false);
// seam=none; no_claim=ping latency.
#[tokio::test(flavor = "multi_thread")]
async fn explicit_db_ping_succeeds_and_healthy_idle_connection_is_reused() {
    let database = TestDatabase::shared();
    let db = pool_of_one(&database).await;
    let pid = idle_backend(&db).await;
    let before = db.acquires();

    tokio::time::sleep(IDLE_PAST_FORMER_WINDOW).await;

    db.ping()
        .await
        .expect("explicit Db::ping must remain live for readiness probes");
    let reused = statement(&db)
        .await
        .expect("the healthy idle connection answers without reconnecting");
    assert_eq!(
        reused, pid,
        "the pool kept the same backend across idleness"
    );
    assert_eq!(db.acquires() - before, 2, "one explicit ping + one query");
    db.close().await;
}
