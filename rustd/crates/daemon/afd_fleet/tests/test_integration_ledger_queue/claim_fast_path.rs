//! Empty `claim_ready_lane` polls short-circuit via `has_ready` without locking
//! `runner.runners` or scanning downstream metadata and run tables, while ready
//! claims preserve host-first lock ordering and populate `catalogue`, `platform`,
//! and predecessor-run fields identically.

use std::collections::BTreeSet;
use std::time::Duration;

use af_core::id::Uuid7;
use afd_fleet::run::{Delivery, Kind, sql::queue};
use sqlx::{AssertSqlSafe, Connection as _, Postgres, SqlSafeStr as _, Transaction};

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

/// Collects every base table name scanned (`*Scan` node with `Actual Loops > 0`)
/// in a Postgres JSON plan tree, ignoring zero-row `ModifyTable` wrappers whose
/// child `One-Time Filter` short-circuited before touching any table scan.
fn collect_executed_scans(node: &serde_json::Value, out: &mut BTreeSet<String>) {
    let loops = node
        .get("Actual Loops")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let is_scan = node
        .get("Node Type")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|kind| kind.ends_with("Scan"));
    if loops > 0
        && is_scan
        && let Some(relation) = node
            .get("Relation Name")
            .and_then(serde_json::Value::as_str)
    {
        out.insert(relation.to_owned());
    }
    if let Some(plan) = node.get("Plan") {
        collect_executed_scans(plan, out);
    }
    if let Some(children) = node.get("Plans").and_then(serde_json::Value::as_array) {
        for child in children {
            collect_executed_scans(child, out);
        }
    }
}

/// Runs `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` on `CLAIM_READY_LANE` as `api_runtime`
/// inside a rolled-back transaction and returns the scanned base relation names.
async fn scanned_relations_for_claim(
    fixtures: &Fixtures,
    runner: &Uuid7,
) -> Checked<BTreeSet<String>> {
    let explain = format!(
        "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {}",
        queue::CLAIM_READY_LANE
    );
    let runtime_line_id = afd_db::test_util::mint_id();
    let parked: Vec<&Uuid7> = Vec::new();
    let mut conn = fixtures.database.acquire().await?;
    let mut tx = conn.begin().await?;
    let plan: sqlx::types::Json<serde_json::Value> =
        sqlx::query_scalar(AssertSqlSafe(explain).into_sql_str())
            .bind(runner)
            .bind(afd_state::sql::FLEET_STATUS_ACTIVE)
            .bind(Duration::from_secs(30))
            .bind(Duration::from_secs(60))
            .bind(afd_state::sql::RUNNER_STATUS_ACTIVE)
            .bind(afd_state::sql::RUN_STATUS_ACTIVE)
            .bind(afd_state::sql::RUN_STATUS_EXPIRED)
            .bind(af_wire::durable_task::CAPABILITY)
            .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
            .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
            .bind(af_core::turn::status::RECEIVED)
            .bind(true)
            .bind(afd_turns::Producer::QuestionAnswer.as_str())
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(&runtime_line_id)
            .bind(None::<Uuid7>)
            .bind(&parked)
            .bind(None::<Uuid7>)
            .bind(af_core::lane::lane_type::CHAT)
            .bind(af_core::lane::lane_type::TASK)
            .bind(af_core::lane::status::RUNNING)
            .bind(af_core::lane::status::CANCELLED)
            .bind(afd_turns::Producer::SlackMention.as_str())
            .bind(afd_app::Provider::Slack.id())
            .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
            .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
            .fetch_one(&mut *tx)
            .await?;
    tx.rollback().await?;
    let mut relations = BTreeSet::new();
    if let Some(items) = plan.0.as_array() {
        for item in items {
            collect_executed_scans(item, &mut relations);
        }
    }
    Ok(relations)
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

/// Base tables skipped when `has_ready` is empty.
const IDLE_SKIPPED: &[&str] = &[
    "runners",
    "fleets",
    "runs",
    "revision",
    "platform_defaults",
    "secrets",
    "activity_counters",
];

/// Base tables skipped when `has_ready` is non-empty but `stamped` is empty.
const UNMATCHED_SKIPPED: &[&str] = &[
    "runs",
    "revision",
    "platform_defaults",
    "secrets",
    "activity_counters",
];

/// Asserts none of `forbidden` appear in `scanned`.
fn assert_none_scanned(scanned: &BTreeSet<String>, forbidden: &[&str], label: &str) {
    for relation in forbidden {
        assert!(
            !scanned.contains(*relation),
            "{label} unexpectedly scanned `{relation}`: {scanned:?}"
        );
    }
}

/// On both an idle queue and a queue with only non-matching ready lanes,
/// `claim_ready_lane` never executes scans on `loops.runs`, `model.revision`,
/// `model.platform_defaults`, `vault.secrets`, or `fleet.activity_counters`.
#[tokio::test]
async fn an_empty_claim_plan_never_executes_metadata_or_run_scans() -> Checked {
    let fixtures = Fixtures::create_isolated().await;
    let (fleet, workspace, tenant, [holder, other]) = seeded_parts::<2>(&fixtures).await;
    let _default = seed_provider_resolution(&fixtures, &fleet).await;
    let _turn = enqueue(&fixtures, &fleet, &workspace).await;
    let runs = fixtures.runs_with_dead_bus();

    // Seed a real row in `loops.runs` and then leave the queue idle (`ready_at IS NULL`).
    let first = next(&runs, &holder).await.ok_or("seed run")?;
    let _issued = issue(&fixtures, &runs, &first, &holder, &tenant).await;

    let idle_scanned = scanned_relations_for_claim(&fixtures, &other).await?;
    assert!(
        idle_scanned.contains("threads"),
        "expected has_ready probe to scan `threads`: {idle_scanned:?}"
    );
    assert_none_scanned(&idle_scanned, IDLE_SKIPPED, "idle claim");

    // Clear `other`'s labels and re-mark the lane ready so `has_ready` matches but
    // `claimed_lane` and `stamped` stay empty.
    let mut conn = fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.runners SET labels = '[]'::jsonb WHERE id = $1")
        .bind(&other)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE loops.threads \
         SET active_run_id = NULL, active_connection_id = NULL, \
             run_expires_at = clock_timestamp() - interval '1 second', ready_at = now() \
         WHERE id = $1",
    )
    .bind(&fleet)
    .execute(&mut *conn)
    .await?;

    let unmatched = scanned_relations_for_claim(&fixtures, &other).await?;
    assert!(unmatched.contains("runners") && unmatched.contains("fleets"));
    assert_none_scanned(&unmatched, UNMATCHED_SKIPPED, "unmatched claim");

    drop((conn, runs));
    fixtures.cleanup().await;
    Ok(())
}
