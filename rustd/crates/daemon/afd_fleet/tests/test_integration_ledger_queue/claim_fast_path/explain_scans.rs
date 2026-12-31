//! Postgres plan-execution proofs verifying skipped base table scans on idle
//! and unmatched claims.

use std::collections::BTreeSet;
use std::time::Duration;

use af_core::id::Uuid7;
use afd_fleet::run::sql::queue;
use sqlx::{AssertSqlSafe, Connection as _, SqlSafeStr as _};

use super::{
    super::{enqueue, next, reassignment::issue},
    Checked,
};
use crate::seed::seeded_parts;
use crate::support::Fixtures;
use crate::test_integration_run_gates::seed::seed_provider_resolution;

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
            .bind(None::<i64>)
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
    let runs = fixtures.runs_with_dead_bus();

    // Completely empty queue (0 rows in `loops.active_turns`, returning the `EmptyQueue` sentinel).
    let empty_scanned = scanned_relations_for_claim(&fixtures, &other).await?;
    assert!(
        empty_scanned.contains("threads"),
        "expected has_ready probe to scan `threads`: {empty_scanned:?}"
    );
    assert_none_scanned(&empty_scanned, IDLE_SKIPPED, "empty queue claim");

    let _turn = enqueue(&fixtures, &fleet, &workspace).await;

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
