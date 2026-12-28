//! A delayed capture rechecks its fence and grants after the fleet lock, and
//! a capture racing a tool-call post of its own run closes no lock cycle.
#![cfg(feature = "test-util")]
#![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

use crate::report_seed::{Held, held};
use af_core::error_code;
use af_wire::memory::{MemoryDelta, MemoryPushRequest, Visibility};
use sqlx::Connection as _;
use std::{borrow::Cow, time::Duration};

#[tokio::test]
async fn delayed_capture_cannot_overwrite_after_a_higher_fence_commits() {
    capture_after_change(true).await;
}

#[tokio::test]
async fn delayed_capture_observes_a_publication_revocation() {
    capture_after_change(false).await;
}

/// A capture that passes the initial fence check, blocks on a `memory.entries`
/// row held by a concurrent forget/write, and finishes after its run deadline
/// expires must roll back rather than persist stale memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expired_run_blocked_on_memory_lock_rolls_back_capture() {
    let run = held().await;
    let memories = afd_memory::Memories::new(
        run.fixtures.database.clone(),
        af_crypto::entropy::Entropy::new(),
    );
    seed_initial_entry(&run).await;

    let mut connection = run.fixtures.database.acquire().await.expect("blocker");
    let (tx, blocker) = hold_memory_entry_lock(&mut connection, &run.fleet).await;
    shorten_run_deadline(&run).await;
    let capture = spawn_capture_write(&run, "expired-write");
    wait_for_capture(&run.fixtures.database, blocker).await;
    wait_until_run_expired(&run.fixtures.database, &run.issued.run_id).await;
    tx.rollback().await.expect("release memory entry lock");

    let refused = capture
        .await
        .expect("capture task")
        .expect_err("expired run capture must roll back");
    assert_eq!(refused.code(), error_code::RUN_STALE_FENCING_TOKEN);
    let stored = memories.load(&run.fleet).await.expect("reload memory");
    let contents: Vec<&str> = stored.memory.iter().map(|e| e.content.as_ref()).collect();
    assert_eq!(contents, ["initial"]);
    run.fixtures.cleanup().await;
}

async fn seed_initial_entry(run: &Held) {
    let initial = MemoryPushRequest {
        fencing_token: run.fence.as_u64(),
        memory: vec![entry("initial", Visibility::Fleet)],
    };
    run.fixtures
        .plane()
        .capture(&run.runner, &run.issued.run_id, &initial, run.now)
        .await
        .expect("seed initial memory entry");
}

async fn shorten_run_deadline(run: &Held) {
    sqlx::query(
        "UPDATE loops.runs SET run_expires_at = clock_timestamp() + interval '1 second' WHERE id = $1",
    )
    .bind(&run.issued.run_id)
    .execute(&mut *run.fixtures.database.acquire().await.expect("expiry"))
    .await
    .expect("shorten run deadline");
}

async fn wait_until_run_expired(db: &afd_db::Db, run_id: &af_core::id::Uuid7) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let expired: bool = sqlx::query_scalar(
            "SELECT clock_timestamp() > run_expires_at FROM loops.runs WHERE id = $1",
        )
        .bind(run_id)
        .fetch_one(&mut *db.acquire().await.expect("clock check"))
        .await
        .expect("check run expiry");
        if expired {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run did not expire within 5s"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn hold_memory_entry_lock<'a>(
    connection: &'a mut sqlx::pool::PoolConnection<sqlx::Postgres>,
    fleet: &af_core::id::Uuid7,
) -> (sqlx::Transaction<'a, sqlx::Postgres>, i32) {
    let mut tx = connection.begin().await.expect("blocker tx");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("assume memory_runtime");
    sqlx::query(
        "SELECT id FROM memory.entries WHERE fleet_id = $1 AND key = 'decision' FOR UPDATE",
    )
    .bind(fleet)
    .fetch_one(&mut *tx)
    .await
    .expect("lock memory entry row");
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("blocker pid");
    (tx, blocker)
}

fn spawn_capture_write(
    run: &Held,
    content: &'static str,
) -> tokio::task::JoinHandle<afd_fleet::Result<afd_memory::Captured>> {
    let (plane, runner, run_id, token, now) = (
        run.fixtures.plane(),
        run.runner.clone(),
        run.issued.run_id.clone(),
        run.fence.as_u64(),
        run.now,
    );
    tokio::spawn(async move {
        let req = MemoryPushRequest {
            fencing_token: token,
            memory: vec![entry(content, Visibility::Fleet)],
        };
        plane.capture(&runner, &run_id, &req, now).await
    })
}

/// The four statements in the order that closed a lock cycle, on two
/// connections: the post holds the run, the capture holds the fleet and
/// queues for the run, then the post's item asks for the fleet through its
/// foreign key. The capture's hold on the fleet lets that key share through,
/// so the post commits and the capture follows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_capture_and_a_tool_post_of_one_run_both_commit() {
    let run = held().await;
    let mut observer = run.fixtures.database.acquire().await.expect("observer");
    let mut connection = run.fixtures.database.acquire().await.expect("poster");
    let mut post = connection.begin().await.expect("post transaction");
    let poster = run.post_holds_run(&mut post).await;
    let capture = tokio::spawn({
        let (plane, runner, run_id) = (
            run.fixtures.plane(),
            run.runner.clone(),
            run.issued.run_id.clone(),
        );
        let request = MemoryPushRequest {
            fencing_token: run.fence.as_u64(),
            memory: vec![entry("own note", Visibility::Fleet)],
        };
        async move {
            plane
                .capture(&runner, &run_id, &request, af_core::clock::now())
                .await
        }
    });
    Held::queued_behind(&mut observer, poster).await;

    let item = run.post_writes_item(&mut post).await;
    post.commit().await.expect("the post commits");
    let captured = capture
        .await
        .expect("capture task")
        .expect("the capture commits after the post");

    assert_eq!((captured.stored, captured.skipped), (1, 0));
    assert!(run.item_kept(&item).await, "the post's item is stored");
    let memories = afd_memory::Memories::new(
        run.fixtures.database.clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let stored = memories.load(&run.fleet).await.expect("memory");
    let notes: Vec<&str> = stored.memory.iter().map(|entry| &*entry.content).collect();
    assert_eq!(notes, ["own note"]);
    drop(observer);
    run.fixtures.cleanup().await;
}

async fn capture_after_change(supersede: bool) {
    let run = held().await;
    let memories = afd_memory::Memories::new(
        run.fixtures.database.clone(),
        af_crypto::entropy::Entropy::new(),
    );
    sqlx::query("UPDATE fleet.fleets SET memory_publishes_workspace=true WHERE id=$1")
        .bind(&run.fleet)
        .execute(&mut *run.fixtures.database.acquire().await.expect("grant"))
        .await
        .expect("allow initial publication");
    let mut connection = run.fixtures.database.acquire().await.expect("blocker");
    let mut tx = connection.begin().await.expect("transaction");
    sqlx::query("SELECT id FROM fleet.fleets WHERE id=$1 FOR NO KEY UPDATE")
        .bind(&run.fleet)
        .execute(&mut *tx)
        .await
        .expect("hold grant row");
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("blocker identity");
    let capture = delayed_capture(&run);
    wait_for_capture(&run.fixtures.database, blocker).await;
    change_authority(&run, &memories, &mut tx, supersede).await;
    tx.commit().await.expect("authority change commits");
    let result = capture.await.expect("capture task");
    assert_capture(&run, &memories, result, supersede).await;
    run.fixtures.cleanup().await;
}

fn delayed_capture(run: &Held) -> tokio::task::JoinHandle<afd_fleet::Result<afd_memory::Captured>> {
    tokio::spawn({
        let (plane, runner, run_id) = (
            run.fixtures.plane(),
            run.runner.clone(),
            run.issued.run_id.clone(),
        );
        let request = MemoryPushRequest {
            fencing_token: run.fence.as_u64(),
            memory: vec![entry("stale", Visibility::Workspace)],
        };
        async move {
            plane
                .capture(&runner, &run_id, &request, af_core::clock::now())
                .await
        }
    })
}

async fn change_authority(
    run: &Held,
    memories: &afd_memory::Memories,
    connection: &mut sqlx::PgConnection,
    supersede: bool,
) {
    if supersede {
        sqlx::query("UPDATE loops.threads SET fencing_token=fencing_token+1 WHERE fleet_id=$1")
            .bind(&run.fleet)
            .execute(&mut *connection)
            .await
            .expect("replacement fence");
        memories
            .capture_on(
                connection,
                &run.fleet,
                &[entry("new holder", Visibility::Fleet)],
                run.now,
            )
            .await
            .expect("replacement writes");
    } else {
        sqlx::query("UPDATE fleet.fleets SET memory_publishes_workspace=false WHERE id=$1")
            .bind(&run.fleet)
            .execute(&mut *connection)
            .await
            .expect("revoke publication");
    }
}

async fn assert_capture(
    run: &Held,
    memories: &afd_memory::Memories,
    result: afd_fleet::Result<afd_memory::Captured>,
    supersede: bool,
) {
    if supersede {
        assert_eq!(
            result.expect_err("old fence refused").code(),
            error_code::RUN_STALE_FENCING_TOKEN
        );
        let stored = memories.load(&run.fleet).await.expect("memory");
        assert_eq!(stored.memory.len(), 1);
        assert_eq!(
            stored.memory.first().expect("one entry").content,
            "new holder"
        );
    } else {
        let stored = result.expect("private capture continues");
        assert_eq!((stored.stored, stored.unpublished), (0, 1));
        assert!(
            memories
                .load(&run.fleet)
                .await
                .expect("memory")
                .memory
                .is_empty(),
            "revoked publication must not store workspace memory"
        );
    }
}

fn entry(content: &'static str, visibility: Visibility) -> MemoryDelta<'static> {
    MemoryDelta {
        key: Cow::Borrowed("decision"),
        content: Cow::Borrowed(content),
        category: Cow::Borrowed("core"),
        visibility,
    }
}

async fn wait_for_capture(database: &afd_db::Db, blocker: i32) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(blocker)
            .fetch_one(&mut *database.acquire().await.expect("observer"))
            .await
            .expect("capture wait");
            if waiting {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("capture queues behind the grant row");
}
