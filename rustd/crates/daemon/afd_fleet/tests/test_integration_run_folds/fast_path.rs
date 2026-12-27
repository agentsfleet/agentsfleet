//! Empty and already-fenced fold polls return without taking row locks on
//! `loops.threads`, while polls with waiting turns still serialize on the
//! thread lock and re-check the fence once the lock is held.

use af_core::error_code::RUN_STALE_FENCING_TOKEN;
use af_core::id::Uuid7;
use afd_turns::Producer;
use sqlx::{Connection as _, Postgres, Transaction};

use super::support::{Checked, STEER_JSON, STEER_TEXT, assign_as_holder, send, workspace_of};
use crate::report_seed::{Held, held};
use crate::rows::{LAPSE, Row};
use crate::run_reads::COLUMN_HELD_UNTIL;

/// Whether any backend is waiting on `$1`'s locks.
const BLOCKING: &str =
    "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))";

/// Acquires `FOR NO KEY UPDATE` on `thread_id` and returns the locking backend pid.
async fn lock_thread(tx: &mut Transaction<'_, Postgres>, thread_id: &Uuid7) -> Checked<i32> {
    let pid: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM loops.threads WHERE id = $1 FOR NO KEY UPDATE",
    )
    .bind(thread_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(pid)
}

/// Returns once some backend queues behind a lock `pid` holds.
async fn wait_for_a_waiter(database: &afd_db::Db, pid: i32) -> Checked {
    let mut probe = database.acquire().await?;
    loop {
        let queued: bool = sqlx::query_scalar(BLOCKING)
            .bind(pid)
            .fetch_one(&mut *probe)
            .await?;
        if queued {
            return Ok(());
        }
        tokio::task::yield_now().await;
    }
}

/// Inserts a second run row copied from `held`'s run so `active_run_id` can point to a
/// real foreign-key target without violating schema constraints.
async fn insert_sibling_run(held: &Held) -> Checked<Uuid7> {
    let sibling = afd_db::test_util::mint_id();
    let mut conn = held.fixtures.database.acquire().await?;
    sqlx::query(
        "INSERT INTO loops.runs \
           (id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, \
            turn_id, turn_created_at, posture, provider, model, last_metered_at, fencing_token, \
            run_expires_at, status, created_at, updated_at) \
         SELECT $2, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, \
                turn_id, turn_created_at, posture, provider, model, last_metered_at, fencing_token, \
                run_expires_at, status, now(), now() \
         FROM loops.runs WHERE id = $1",
    )
    .bind(&held.issued.run_id)
    .bind(&sibling)
    .execute(&mut *conn)
    .await?;
    Ok(sibling)
}

/// Asserts that `assign_folds` for `held` with `fence` refuses with `RUN_STALE_FENCING_TOKEN`.
async fn assert_fenced(held: &Held, fence: u64, label: &str) -> Checked {
    let result = held
        .runs
        .assign_folds(&held.runner, &held.issued.run_id, fence, 0)
        .await;
    let Err(err) = result else {
        return Err(format!("{label}: expected stale fence refusal, got Ok").into());
    };
    assert_eq!(err.code(), RUN_STALE_FENCING_TOKEN, "{label}: {err}");
    Ok(())
}

/// An empty fold poll on step 1 (`after_sequence = 0`, while the run's own head
/// turn is still in `loops.active_turns`) completes without blocking behind a
/// concurrent `FOR NO KEY UPDATE` holder on `loops.threads`.
#[tokio::test]
async fn an_empty_fold_poll_does_not_block_on_thread_lock() -> Checked {
    let held = held().await;
    let mut holder = held.fixtures.database.acquire().await?;
    let mut locked = holder.begin().await?;
    lock_thread(&mut locked, &held.fleet).await?;

    let assigned = assign_as_holder(&held, 0).await?;
    assert!(assigned.is_empty(), "no ahead turns to fold: {assigned:?}");

    locked.rollback().await?;
    drop(holder);
    held.fixtures.cleanup().await;
    Ok(())
}

/// A fold poll with a waiting steer still acquires the thread lock (queuing behind
/// a concurrent `FOR NO KEY UPDATE` holder) and folds the message once released.
#[tokio::test]
async fn a_fold_poll_with_an_ahead_turn_locks_and_folds() -> Checked {
    let held = held().await;
    let workspace = workspace_of(&held).await?;
    let waiting = send(&held, &workspace, Producer::Steer, STEER_JSON).await?;

    let mut holder = held.fixtures.database.acquire().await?;
    let mut locked = holder.begin().await?;
    let pid = lock_thread(&mut locked, &held.fleet).await?;

    let mut poll = Box::pin(assign_as_holder(&held, 0));
    let waited = tokio::select! {
        _ = &mut poll => false,
        queued = wait_for_a_waiter(&held.fixtures.database, pid) => { queued?; true }
    };
    assert!(
        waited,
        "fold poll with ahead turn must queue behind thread lock"
    );

    locked.rollback().await?;
    let assigned = (&mut poll).await?;
    drop(poll);
    assert_eq!(assigned, [waiting.assigned(STEER_TEXT)]);

    drop(holder);
    held.fixtures.cleanup().await;
    Ok(())
}

/// Already-fenced and superseded attempts return `RUN_STALE_FENCING_TOKEN`
/// without waiting on `loops.threads`: mismatched caller fence, bumped thread
/// fence, and mismatched `active_run_id` are all caught unlocked by the probe.
#[tokio::test]
async fn a_fenced_or_superseded_run_returns_stale_fence_without_locking() -> Checked {
    let held = held().await;
    let fence = held.fence.as_u64();

    // Case 1: caller presents a mismatched fencing token while thread is locked.
    let mut holder = held.fixtures.database.acquire().await?;
    let mut locked = holder.begin().await?;
    lock_thread(&mut locked, &held.fleet).await?;
    assert_fenced(&held, fence + 1, "mismatched caller fence").await?;
    locked.rollback().await?;

    // Case 2: active_run_id points to another run while thread is locked.
    let sibling = insert_sibling_run(&held).await?;
    let mut writer = held.fixtures.database.acquire().await?;
    sqlx::query("UPDATE loops.threads SET active_run_id = $2 WHERE id = $1")
        .bind(&held.fleet)
        .bind(&sibling)
        .execute(&mut *writer)
        .await?;
    let mut locked = holder.begin().await?;
    lock_thread(&mut locked, &held.fleet).await?;
    assert_fenced(&held, fence, "mismatched active_run_id").await?;
    locked.rollback().await?;

    // Case 3: thread fencing_token moved past this run while thread is locked.
    sqlx::query(
        "UPDATE loops.threads SET active_run_id = NULL, fencing_token = fencing_token + 1 WHERE id = $1",
    )
    .bind(&held.fleet)
    .execute(&mut *writer)
    .await?;
    let mut locked = holder.begin().await?;
    lock_thread(&mut locked, &held.fleet).await?;
    assert_fenced(&held, fence, "superseded thread fence").await?;
    locked.rollback().await?;

    drop(writer);
    drop(holder);
    held.fixtures.cleanup().await;
    Ok(())
}

/// If a waiting fold poll passes the unlocked probe and another writer supersedes
/// the thread while the poll queues on `loops.threads`, the locked `fence_check`
/// catches the race and returns `RUN_STALE_FENCING_TOKEN` without mutating inbox rows.
#[tokio::test]
async fn a_concurrent_supersede_while_waiting_on_thread_lock_returns_stale_fence() -> Checked {
    let held = held().await;
    let workspace = workspace_of(&held).await?;
    let waiting = send(&held, &workspace, Producer::Steer, STEER_JSON).await?;

    let mut holder = held.fixtures.database.acquire().await?;
    let mut supersede = holder.begin().await?;
    let pid = lock_thread(&mut supersede, &held.fleet).await?;

    let mut poll =
        Box::pin(
            held.runs
                .assign_folds(&held.runner, &held.issued.run_id, held.fence.as_u64(), 0),
        );
    let waited = tokio::select! {
        _ = &mut poll => false,
        queued = wait_for_a_waiter(&held.fixtures.database, pid) => { queued?; true }
    };
    assert!(waited, "fold poll must queue behind superseding writer");

    sqlx::query("UPDATE loops.threads SET fencing_token = fencing_token + 1 WHERE id = $1")
        .bind(&held.fleet)
        .execute(&mut *supersede)
        .await?;
    supersede.commit().await?;

    let result = (&mut poll).await;
    drop(poll);
    let Err(err) = result else {
        return Err("superseded fold poll must return stale fence".into());
    };
    assert_eq!(err.code(), RUN_STALE_FENCING_TOKEN);

    let untouched: bool = sqlx::query_scalar(
        "SELECT input_run_id IS NULL AND input_fence IS NULL FROM loops.active_turns WHERE id = $1",
    )
    .bind(&waiting.id)
    .fetch_one(&mut *holder)
    .await?;
    assert!(untouched, "fenced poll must not stamp inbox turns");

    drop(holder);
    held.fixtures.cleanup().await;
    Ok(())
}

/// An expired run returns empty without blocking when no ahead turns exist, and
/// still refuses to fold when an ahead turn does exist.
#[tokio::test]
async fn an_expired_run_returns_empty_with_and_without_ahead_turns() -> Checked {
    let held = held().await;
    let workspace = workspace_of(&held).await?;
    held.fixtures
        .age(Row::Run(&held.issued.run_id), COLUMN_HELD_UNTIL, LAPSE)
        .await;

    let mut holder = held.fixtures.database.acquire().await?;
    let mut locked = holder.begin().await?;
    lock_thread(&mut locked, &held.fleet).await?;
    assert_eq!(assign_as_holder(&held, 0).await?, Vec::new());
    locked.rollback().await?;

    let waiting = send(&held, &workspace, Producer::Steer, STEER_JSON).await?;
    assert_eq!(assign_as_holder(&held, 0).await?, Vec::new());
    let untouched: bool = sqlx::query_scalar(
        "SELECT input_run_id IS NULL AND input_fence IS NULL FROM loops.active_turns WHERE id = $1",
    )
    .bind(&waiting.id)
    .fetch_one(&mut *holder)
    .await?;
    assert!(untouched, "expired run must not stamp waiting turns");

    drop(holder);
    held.fixtures.cleanup().await;
    Ok(())
}
