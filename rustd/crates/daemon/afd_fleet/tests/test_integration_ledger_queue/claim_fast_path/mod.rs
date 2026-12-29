//! Empty `claim_ready_lane` polls short-circuit via `has_ready` without locking
//! `runner.runners` or scanning downstream metadata and run tables, while ready
//! claims preserve host-first lock ordering and populate `catalogue`, `platform`,
//! and predecessor-run fields identically.

mod explain_scans;
mod fallback_and_stale;

use af_core::id::Uuid7;
use afd_fleet::run::{Delivery, Kind};
use sqlx::{Connection as _, Postgres, Transaction};

use super::{enqueue, next, reassignment::issue};
use crate::rows::Row;
use crate::seed::seeded_parts;
use crate::support::Fixtures;
use crate::test_integration_run_gates::seed::seed_provider_resolution;

type Checked<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Whether any backend is waiting on `$1`'s locks.
const BLOCKING: &str =
    "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))";

/// Acquires `FOR UPDATE` on `runner` and returns the locking backend pid.
async fn lock_runner(tx: &mut Transaction<'_, Postgres>, runner: &Uuid7) -> Checked<i32> {
    let pid: i32 =
        sqlx::query_scalar("SELECT pg_backend_pid() FROM runner.runners WHERE id = $1 FOR UPDATE")
            .bind(runner)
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

/// With zero ready threads, an empty claim poll short-circuits before `host` and
/// returns `None` without blocking behind an exclusive lock on `runner.runners`.
#[tokio::test]
async fn an_empty_claim_poll_skips_runner_lock_and_returns_none() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let (_fleet, _workspace, _tenant, [runner]) = seeded_parts::<1>(&fixtures).await;
    let runs = fixtures.runs_with_dead_bus();

    let mut holder = fixtures.database.acquire().await?;
    let mut locked = holder.begin().await?;
    lock_runner(&mut locked, &runner).await?;

    let claimed = next(&runs, &runner).await;
    assert!(
        claimed.is_none(),
        "idle queue must answer None without blocking"
    );

    locked.rollback().await?;
    drop((holder, runs));
    fixtures.cleanup().await;
    Ok(())
}

/// With a ready thread waiting, `claim_ready_lane` preserves host-first lock
/// ordering on `runner.runners` and populates `catalogue_version`, `platform_key`,
/// and fleet counters when `stamped` produces a row.
#[tokio::test]
async fn a_ready_claim_locks_runner_and_populates_metadata() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let (fleet, workspace, _tenant, [runner]) = seeded_parts::<1>(&fixtures).await;
    let _default = seed_provider_resolution(&fixtures, &fleet).await;
    let turn_id = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();

    let mut holder = fixtures.database.acquire().await?;
    sqlx::query("UPDATE model.revision SET number = 7 WHERE id = 1")
        .execute(&mut *holder)
        .await?;
    sqlx::query("UPDATE runner.runners SET run_version = 13 WHERE id = $1")
        .bind(&runner)
        .execute(&mut *holder)
        .await?;
    let mut locked = holder.begin().await?;
    let pid = lock_runner(&mut locked, &runner).await?;

    let mut claim = Box::pin(next(&runs, &runner));
    let waited = tokio::select! {
        _ = &mut claim => false,
        queued = wait_for_a_waiter(&fixtures.database, pid) => { queued?; true }
    };
    assert!(waited, "ready claim must queue behind runner lock");
    locked.rollback().await?;
    let acquired = (&mut claim).await.ok_or("ready turn must be claimed")?;
    drop(claim);

    let events = acquired
        .opened
        .received
        .counters
        .map(|c| c.events_processed);
    assert_eq!(
        (acquired.turn_id, acquired.kind, acquired.fence.as_i64()),
        (turn_id, Kind::Fresh, 1)
    );
    assert_eq!(
        (acquired.predecessor_run_id, acquired.earlier_runs),
        (None, 0)
    );
    assert_eq!(
        (acquired.opened.received.delivery, events),
        (Delivery::First, Some(1))
    );
    assert_eq!(acquired.opened.catalogue_version, 7);
    assert_eq!(acquired.opened.host_run_version, 13);
    assert!(acquired.opened.platform_key.is_some());

    drop((holder, runs));
    fixtures.cleanup().await;
    Ok(())
}

/// A ready reassignment through `claim_ready_lane` still bumps and settles the
/// lapsed predecessor run and populates `catalogue` and `platform` metadata.
#[tokio::test]
async fn a_reassigned_claim_bumps_lapsed_run_and_populates_metadata() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let (fleet, workspace, tenant, [holder, poller]) = seeded_parts::<2>(&fixtures).await;
    let _default = seed_provider_resolution(&fixtures, &fleet).await;
    let turn_id = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();

    let first = next(&runs, &holder).await.ok_or("first assignment")?;
    let issued = issue(&fixtures, &runs, &first, &holder, &tenant).await;
    fixtures.lapse_holder(&issued, &fleet).await;

    // Re-mark `ready_at` so `claim_ready_lane` (not the recovery fallback) performs
    // the reassignment and exercises `prior_run`, `bumped`, and `bumped_runtime`.
    let mut conn = fixtures.database.acquire().await?;
    sqlx::query("UPDATE model.revision SET number = 9 WHERE id = 1")
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE loops.threads \
         SET active_run_id = NULL, active_connection_id = NULL, ready_at = now() \
         WHERE id = $1",
    )
    .bind(&fleet)
    .execute(&mut *conn)
    .await?;

    let reassigned = next(&runs, &poller).await.ok_or("reassigned claim")?;
    assert_eq!(reassigned.turn_id, turn_id);
    assert_eq!(reassigned.kind, Kind::Reassigned);
    assert_eq!(reassigned.predecessor_run_id, Some(issued.clone()));
    assert_eq!(reassigned.earlier_runs, 1);
    assert_eq!(reassigned.fence.as_i64(), first.fence.as_i64() + 1);
    assert_eq!(reassigned.opened.catalogue_version, 9);
    assert!(reassigned.opened.platform_key.is_some());
    assert_eq!(
        fixtures.text(Row::Run(&issued), "status").await.as_deref(),
        Some(afd_state::sql::RUN_STATUS_EXPIRED)
    );

    drop((conn, runs));
    fixtures.cleanup().await;
    Ok(())
}
