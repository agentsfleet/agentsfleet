//! The fleet, workspace and thread reads keep their scope,
//! cursor and `since` as index conditions under a generic plan.
//!
//! sqlx prepares each text once per connection, and Postgres may then plan it
//! once for every value. A bound that plan cannot decide — anything behind
//! `IS NULL OR` — becomes a filter, and a deep page then reads every newer row
//! to reach its cursor. Two halves prove the split texts avoid that:
//!
//! - the pages run through `History` a few rows at a time, so every text runs
//!   with the binds `History` hands it, and each walk must return every row
//!   once in keyset order, including two events in one millisecond;
//! - `EXPLAIN (GENERIC_PLAN)` of every text `History` runs must show what
//!   `expected.rs` states for it, at two spreads of data.
//!
//! The plans are asked of a database of this test's own, migrated from
//! `afd_db/schema/`, so its statistics describe the spread and nothing else. The
//! shared lane's table is one fleet per workspace from every other suite's
//! fixtures, and its row count grows through a run: against it the fleet and
//! workspace indexes tie for a fleet read, and the planner's pick is noise.
//! Each spread holds several fleets per workspace, is seeded in a transaction
//! that rolls back, and is analysed, which also fills the dependency
//! statistics `afd_db/schema/922` declares; without them a fleet-scoped plan sorts.
//! No planner switch is touched: a priced-out alternative would prove only
//! that SOME index is usable.
//!
//! Named `test_integration_*`; `make test-integration` runs it.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use afd_db::config::DbRole;
use afd_db::test_util::{FIXTURE_HTTP_EGRESS, TenantSeed, TestDatabase, mint_id};
use afd_db::{Db, Migrator};
use afd_turns::view::{READ_TEXTS, SELECT_DETAIL_TEXT};
use sqlx::{AssertSqlSafe, PgConnection, Row as _};

use crate::support::TurnsLane;

mod bodies;
mod expected;
mod walk;

/// The decoy spreads the plans are asked against, as `(workspaces, fleets per
/// workspace, events per fleet)`: a small history and a larger one, because
/// the planner's choice between walking an index and sorting turns on how
/// many rows it expects.
const SPREADS: [(i32, i32, i32); 2] = [(20, 5, 40), (50, 10, 200)];

/// The first decoy event's instant, and the tenant's.
const DECOY_AT: jiff::Timestamp = jiff::Timestamp::constant(1_700_000_000, 0);

/// Decoy workspaces, their fleets and their events, in one statement.
///
/// Most events are steers and a quarter are fires of a few schedules per
/// fleet, so the actor column has the spread a deployment's has: one value
/// common and many rare, which is what an exact actor read is costed against.
/// Mark the synthetic history as already counted, as for turns opened in the
/// active ledger. The index plans need all 100,000 rows, but do not read
/// activity counters. Recounting every opening can exhaust the CI job.
const SEED_SPREAD: &str = "
WITH workspaces AS (
    INSERT INTO identity.workspaces (id, tenant_id, name, created_at)
    SELECT uuidv7(), $1, 'plan-probe-' || w, $2::timestamptz
      FROM generate_series(1, $3) w
    RETURNING id
), fleets AS (
    INSERT INTO fleet.fleets
      (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains,
       required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version,
       created_at, updated_at)
    SELECT uuidv7(), workspaces.id, $1, 'plan-probe-' || f, 'active', NULL, $6, false,
           '{}'::text[], false, false, 1, $2::timestamptz, $2::timestamptz
      FROM workspaces, generate_series(1, $4) f
    RETURNING id, workspace_id, tenant_id
), lanes AS (
    INSERT INTO loops.threads
      (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token,
       run_expires_at, created_at, updated_at)
    SELECT id, workspace_id, id, tenant_id, 'chat', 'idle', 0,
           $2::timestamptz, $2::timestamptz, $2::timestamptz FROM fleets
)
INSERT INTO loops.done_turns
  (thread_id, fleet_id, workspace_id, id, actor, kind, status, request_json,
   resumes_turn_id, opened_at, settled_at, created_at, opening_counted)
SELECT fleets.id, fleets.id, fleets.workspace_id, uuidv7(),
       CASE WHEN e % 4 = 0 THEN 'cron:' || fleets.id || ':' || (e % 8) ELSE 'steer:api' END,
       CASE WHEN e % 10 = 0 THEN 'continuation' WHEN e % 8 = 0 THEN 'activity' ELSE 'chat' END,
       'completed', '{}'::jsonb,
       CASE WHEN e % 10 = 0 THEN uuidv7() ELSE NULL END,
       $2::timestamptz + e * interval '1 millisecond',
       $2::timestamptz + e * interval '1 millisecond',
       $2::timestamptz + e * interval '1 millisecond', TRUE
  FROM fleets, generate_series(1, $5) e";

/// Refreshes the statistics every plan here is costed from, the dependency
/// statistics among them.
const ANALYZE_EVENTS: &str = "ANALYZE loops.done_turns";

/// Runs one statement that returns nothing worth reading.
async fn run(connection: &mut PgConnection, statement: &'static str) {
    sqlx::query(statement)
        .execute(&mut *connection)
        .await
        .unwrap_or_else(|failure| panic!("{statement}: {failure}"));
}

/// The generic plan of `text`, one line per plan row. Shared with the
/// waiting read's plan case in `test_integration_thread_queued.rs`.
pub(crate) async fn explain_generic(connection: &mut PgConnection, text: &str) -> String {
    // The simple protocol, because the text's placeholders stay unbound: a
    // prepared EXPLAIN would ask for values. The text is this crate's own
    // constant with a keyword in front of it, never input.
    sqlx::raw_sql(AssertSqlSafe(format!("EXPLAIN (GENERIC_PLAN) {text}")))
        .fetch_all(&mut *connection)
        .await
        .expect("every read text must be explainable")
        .iter()
        .map(|row| row.try_get::<String, _>(0).expect("a plan line is text"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A database of this test's own, migrated from `afd_db/schema/`, and the tenant
/// its decoys belong to.
pub(crate) async fn private_database() -> (TestDatabase, Db, Uuid7) {
    let database = TestDatabase::create().await;
    let db = database.open(DbRole::Migrator, &[]).await;
    Migrator::new()
        .run(&db)
        .await
        .expect("the private database must migrate");
    let tenant = mint_id();
    let mut connection = db.acquire().await.expect("a private connection");
    // The one tenant every decoy workspace belongs to.
    TenantSeed::new(&tenant)
        .name("plan-probe")
        .at(DECOY_AT)
        .insert(&mut *connection)
        .await
        .expect("the decoy tenant must insert");
    drop(connection);
    (database, db, tenant)
}

/// Every text's generic plan against one decoy spread, which rolls back.
async fn generic_plans(
    db: &Db,
    tenant: &Uuid7,
    (workspaces, fleets, events): (i32, i32, i32),
) -> Vec<(&'static str, String)> {
    let mut connection = db.acquire().await.expect("a private connection");
    run(&mut connection, "BEGIN").await;
    sqlx::query(SEED_SPREAD)
        .bind(tenant)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(DECOY_AT))
        .bind(workspaces)
        .bind(fleets)
        .bind(events)
        .bind(FIXTURE_HTTP_EGRESS)
        .execute(&mut *connection)
        .await
        .expect("the decoy spread must insert");
    run(&mut connection, ANALYZE_EVENTS).await;
    run(&mut connection, "ANALYZE loops.active_turns").await;

    let mut plans = Vec::new();
    for (name, text) in READ_TEXTS {
        plans.push((name, explain_generic(&mut connection, text).await));
    }
    sqlx::query(SEED_ACTIVE_SPREAD)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(DECOY_AT))
        .execute(&mut *connection)
        .await
        .expect("the active decoy spread must insert");
    run(&mut connection, "ANALYZE loops.active_turns").await;
    plans.push((
        "turn detail",
        explain_generic(&mut connection, SELECT_DETAIL_TEXT).await,
    ));
    run(&mut connection, "ROLLBACK").await;
    plans
}

/// Seeds active turns (a quarter with `resumes_turn_id`) across the already-seeded
/// decoy threads so `SELECT_DETAIL`'s continuation lookup over `loops.active_turns`
/// is costed against a multi-page hot queue rather than an empty table.
const SEED_ACTIVE_SPREAD: &str = "
INSERT INTO loops.active_turns
  (id, thread_id, fleet_id, workspace_id, kind, actor, status, request_json,
   resumes_turn_id, opened_at, created_at, updated_at)
SELECT uuidv7(), l.id, l.fleet_id, l.workspace_id,
       CASE WHEN n % 4 = 0 THEN 'continuation' ELSE 'chat' END, 'steer:api', 'received', '{}'::jsonb,
       CASE WHEN n % 4 = 0 THEN uuidv7() ELSE NULL END,
       NULL,
       $1::timestamptz + n * interval '1 millisecond',
       $1::timestamptz + n * interval '1 millisecond'
  FROM loops.threads l, generate_series(1, 4) n";

/// `SELECT_DETAIL` resolves `continued_by_turn_id` through the covering partial
/// indexes on both `active_turns` and `done_turns` under a generic plan.
fn assert_detail_continuation_plan(spread: (i32, i32, i32), plan: &str) {
    for index in [
        "idx_active_turns_fleet_id_resumes_turn_id",
        "idx_done_turns_fleet_id_resumes_turn_id",
    ] {
        assert!(
            plan.contains(&format!("Index Only Scan using {index}")),
            "turn detail at spread {spread:?} did not index-only scan {index}:\n{plan}"
        );
    }
}

/// The plan's lines that start with `label`, trimmed.
fn labelled<'plan>(plan: &'plan str, label: &str) -> Vec<&'plan str> {
    plan.lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with(label))
        .collect()
}

/// Lines of `plan` belonging to scans over cold `loops.done_turns` (stopping at
/// the hot `loops.active_turns` branch or `SubPlan` section, since `loops.active_turns` holds at
/// most one opened row per active fleet and intentionally avoids secondary
/// history indexes to keep intake fast).
fn messages_branch(plan: &str) -> String {
    let mut out = String::new();
    let mut in_messages = false;
    for line in plan.lines() {
        let trimmed = line.trim_start();
        if trimmed.contains(" on done_turns") {
            in_messages = true;
        } else if trimmed.contains(" on active_turns") || trimmed.starts_with("SubPlan ") {
            in_messages = false;
        }
        if in_messages {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Every one of `bounds` is an index condition of the `loops.done_turns` scan,
/// and none is left to a row-by-row filter on `loops.done_turns`.
fn assert_bounds_are_index_conditions(name: &str, plan: &str, bounds: &[&str]) {
    let branch = messages_branch(plan);
    let conditions = labelled(&branch, "Index Cond:");
    let filters = labelled(&branch, "Filter:");
    for bound in bounds {
        assert!(
            conditions.iter().any(|line| line.contains(bound)),
            "{name}: `{bound}` is not an index condition on loops.done_turns:\n{plan}"
        );
        assert!(
            !filters.iter().any(|line| line.contains(bound)),
            "{name}: `{bound}` is filtered row by row on loops.done_turns:\n{plan}"
        );
    }
}

/// `plan` walks `index` in order with every one of `bounds` on it, and sorts
/// nothing — the plan that lets `LIMIT` stop the read at one page.
fn assert_walks_the_index(name: &str, plan: &str, index: &str, bounds: &[&str]) {
    let mut lines = plan.lines().skip_while(|line| !line.contains(index));
    let walk = lines.next().unwrap_or_default();
    let condition = lines.next().unwrap_or_default();
    assert!(
        walk.contains(&format!("Index Scan using {index} on done_turns "))
            && bounds.iter().all(|bound| condition.contains(bound)),
        "{name} does not walk {index} in order with its bounds:\n{plan}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_event_list_plans_use_the_index() {
    let lane = TurnsLane::open().await;
    let seeded = walk::seed_walk(&lane).await;
    walk::assert_walks(&lane, &seeded).await;

    lane.cleanup().await;

    let (database, db, tenant) = private_database().await;
    for spread in SPREADS {
        let plans = generic_plans(&db, &tenant, spread).await;
        assert_eq!(
            plans.len(),
            expected::EXPECTED.len() + 1,
            "a text has no expectation"
        );
        let detail_plan = plans
            .iter()
            .find(|(planned, _)| *planned == "turn detail")
            .map_or_else(|| panic!("turn detail plan missing"), |(_, p)| p.as_str());
        assert_detail_continuation_plan(spread, detail_plan);
        for (name, ordered, bounds) in expected::EXPECTED {
            let plan = plans
                .iter()
                .find(|(planned, _)| *planned == name)
                .map_or_else(
                    || panic!("{name} is not a text History runs"),
                    |(_, plan)| plan.as_str(),
                );
            let name = format!("{name} at spread {spread:?}");
            assert_bounds_are_index_conditions(&name, plan, bounds);
            if let Some(index) = ordered {
                assert_walks_the_index(&name, plan, index, bounds);
            }
        }
    }
    db.close().await;
    database.cleanup().await;
}
