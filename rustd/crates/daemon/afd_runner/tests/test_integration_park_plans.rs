//! The heartbeat's park reconcile reaches its threads through the partial index
//! `afd_db/schema/1820` builds for it, under the generic plan a prepared statement
//! settles on.
//!
//! sqlx prepares `RECONCILE_PARKS` once per connection, and Postgres may
//! then plan it once for every runner. A partial index serves that plan only
//! when the statement's own predicate implies the index's whatever the binds
//! are, which `park_expires_at IS NOT NULL`, a literal in both, does. An index
//! whose predicate drifted from the statement's would leave every beat of
//! every runner reading each thread that runner was ever last on.
//!
//! The plan is asked of a database of this test's own, migrated from
//! `afd_db/schema/`, seeded with mostly unparked threads in a transaction that rolls
//! back, and analysed, so its statistics describe the spread and nothing else:
//! the shape `afd_turns`' `test_integration_list_plans/mod.rs` set. That suite asks
//! `EXPLAIN (GENERIC_PLAN)`, which cannot type every parameter; here the text
//! is prepared with the types sqlx binds and explained with generic plans
//! forced.
//! No planner switch is touched, so the index wins on cost or not at all.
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
use afd_runner::connections::test_util::{MS_PER_SEC, REAP_EXPIRED, REAP_SUPERSEDED};
use afd_runner::sql::parked::RECONCILE_PARKS;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgConnection, Row as _};

/// The index under test.
const PARKED_INDEX: &str = "idx_runner_parks_runner_id";

/// The spreads the plan is asked against, as `(runners, threads per runner, one
/// thread in this many parked)`: `runner.parks` stores only parked sandboxes (never
/// unparked threads), so spreads populate multi-page parked tables across 40 and 80 runners.
const SPREADS: [(i32, i32, i32); 2] = [(40, 250, 10), (80, 250, 10)];

/// The instant every seeded row is stamped at.
const SEEDED_AT: Timestamp = Timestamp::constant(1_700_000_000, 0);

/// Runners, a fleet per thread, and the threads, dealt round the runners, every
/// `$5`th parked: `$1` tenant, `$2` instant, `$3` runners, `$4` threads each, and
/// each fleet using the network policy in `$6`.
const SEED_SPREAD: &str = "
WITH workspace AS (
    INSERT INTO identity.workspaces (id, tenant_id, name, created_at)
    VALUES (uuidv7(), $1, 'park-plan', $2)
    RETURNING id
), runners AS (
    INSERT INTO runner.runners
      (id, host_id, token_hash, sandbox_tier, status, labels, network_policy,
       registry_allowlist, worker_count, last_seen_at, run_version, durable_tasks_enabled,
       created_at, updated_at, platform_owned)
    SELECT uuidv7(), 'park-plan-' || r, 'park-plan-' || r, 'firecracker', 'active',
           '[]'::jsonb, 'deny_all_egress', '[]'::jsonb, 1, $2, 0, true, $2, $2, true
      FROM generate_series(1, $3) r
    RETURNING id
), ranked AS (
    SELECT id, row_number() OVER (ORDER BY id) - 1 AS rank FROM runners
), fleets AS (
    INSERT INTO fleet.fleets
      (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains,
       required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version,
       created_at, updated_at)
    SELECT uuidv7(), workspace.id, $1, 'park-plan-' || f, 'active', NULL, $6, false, '{}',
           false, false, 1, $2, $2
      FROM workspace, generate_series(1, $3 * $4) f
    RETURNING id, workspace_id, tenant_id
), threads AS (
    SELECT id, workspace_id, tenant_id, row_number() OVER (ORDER BY id) - 1 AS n FROM fleets
), inserted_threads AS (
    INSERT INTO loops.threads
      (id, workspace_id, fleet_id, tenant_id, thread_type, status, last_runner_id,
       fencing_token, run_expires_at, created_at, updated_at)
    SELECT threads.id, threads.workspace_id, threads.id, threads.tenant_id, 'chat', 'idle',
           ranked.id, 1, $2, $2, $2
      FROM threads JOIN ranked ON ranked.rank = threads.n % $3
    RETURNING id, last_runner_id
)
INSERT INTO runner.parks
  (thread_id, runner_id, expires_at, created_at, updated_at)
SELECT t.id, t.last_runner_id, $2 + interval '1 millisecond', $2, $2
  FROM inserted_threads t
  JOIN threads th ON th.id = t.id
 WHERE th.n % $5 = 0";

/// Refreshes the statistics the plan is costed from.
const ANALYZE_THREADS: &str = "ANALYZE runner.parks";

/// Plans every prepared statement once for all binds, as a cached plan does.
const FORCE_GENERIC: &str = "SET LOCAL plan_cache_mode = force_generic_plan";

/// The reconcile's text prepared with the types sqlx binds it with: the
/// runner and the listed fleets as uuids, the beat interval as an interval,
/// whether the beat is closing, and the active fleet status text.
const PREPARE_RECONCILE: &str =
    "PREPARE reconcile_parks (uuid, uuid[], interval, boolean, text) AS ";

/// Its plan. The values are placeholders a generic plan never reads.
const EXPLAIN_RECONCILE: &str = "EXPLAIN EXECUTE reconcile_parks \
('01890a5d-ac96-774b-bcce-b302099a80a1', '{}', '10 seconds', false, 'active')";

/// Drops the prepared text, which outlives the transaction.
const DEALLOCATE_RECONCILE: &str = "DEALLOCATE reconcile_parks";

/// Runs one statement that returns nothing worth reading. Every text is this
/// file's own constant, never input.
async fn run(connection: &mut PgConnection, statement: &str) {
    sqlx::raw_sql(AssertSqlSafe(statement.to_owned()))
        .execute(&mut *connection)
        .await
        .unwrap_or_else(|failure| panic!("{statement}: {failure}"));
}

/// A database of this test's own, migrated from `afd_db/schema/`, and its tenant.
async fn private_database() -> (TestDatabase, Db, Uuid7) {
    let database = TestDatabase::create().await;
    let db = database.open(DbRole::Migrator, &[]).await;
    Migrator::new()
        .run(&db)
        .await
        .expect("the private database must migrate");
    let tenant = mint_id();
    let mut connection = db.acquire().await.expect("a private connection");
    // The one tenant every seeded row belongs to.
    TenantSeed::new(&tenant)
        .name("park-plan")
        .at(SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the tenant must insert");
    drop(connection);
    (database, db, tenant)
}

async fn seed_spread(
    connection: &mut PgConnection,
    tenant: &Uuid7,
    (runners, each, parked_one_in): (i32, i32, i32),
) {
    sqlx::query(SEED_SPREAD)
        .bind(tenant)
        .bind(SEEDED_AT.to_sqlx())
        .bind(runners)
        .bind(each)
        .bind(parked_one_in)
        .bind(FIXTURE_HTTP_EGRESS)
        .execute(connection)
        .await
        .expect("the spread must insert");
}

/// The reconcile's generic plan against one spread, which rolls back.
async fn generic_plan(db: &Db, tenant: &Uuid7, spread: (i32, i32, i32)) -> String {
    let mut connection = db.acquire().await.expect("a private connection");
    run(&mut connection, "BEGIN").await;
    seed_spread(&mut connection, tenant, spread).await;
    run(&mut connection, ANALYZE_THREADS).await;
    run(&mut connection, FORCE_GENERIC).await;
    run(
        &mut connection,
        &format!("{PREPARE_RECONCILE}{RECONCILE_PARKS}"),
    )
    .await;
    let plan = sqlx::raw_sql(AssertSqlSafe(EXPLAIN_RECONCILE))
        .fetch_all(&mut *connection)
        .await
        .expect("the reconcile must be explainable")
        .iter()
        .map(|row| row.try_get::<String, _>(0).expect("a plan line is text"))
        .collect::<Vec<_>>()
        .join("\n");
    run(&mut connection, DEALLOCATE_RECONCILE).await;
    run(&mut connection, "ROLLBACK").await;
    plan
}

#[tokio::test(flavor = "multi_thread")]
async fn test_the_park_reconcile_clears_through_the_parked_index() {
    let (database, db, tenant) = private_database().await;

    for spread in SPREADS {
        let plan = generic_plan(&db, &tenant, spread).await;
        assert!(
            plan.contains("$1"),
            "not a generic plan at {spread:?}:\n{plan}"
        );
        assert!(
            plan.contains(PARKED_INDEX),
            "the reconcile does not use {PARKED_INDEX} at {spread:?}:\n{plan}"
        );
    }
    db.close().await;
    database.cleanup().await;
}

// One connection owns a lane without a run. The reapers must find and release
// it even though no run can point them at the thread.
const SEED_REAP: &str = "
WITH lane AS (
    SELECT id, last_runner_id FROM loops.threads ORDER BY id LIMIT 1
), host AS (
    INSERT INTO runner.connections (id, runner_id, heartbeat_expires_at, created_at, updated_at)
    SELECT $1, last_runner_id, now() - interval '1 second', now(), now() FROM lane
    RETURNING id, runner_id
), history AS (
    INSERT INTO loops.runs (
        id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, turn_id,
        turn_created_at, posture, provider, model, last_metered_at, fencing_token, run_expires_at,
        status, created_at, updated_at, settled_at, billed_at)
    SELECT uuidv7(), t.id, h.runner_id, h.id, t.fleet_id, t.workspace_id, t.tenant_id, uuidv7(),
           now(), 'platform', 'openai', 'gpt-4o-mini', now(), 1, now(), $2, now(), now(), now(), now()
    FROM loops.threads t CROSS JOIN host h
)
UPDATE loops.threads SET active_connection_id = host.id FROM lane, host
WHERE loops.threads.id = lane.id RETURNING loops.threads.id";

fn visits(node: &Value, table: &str) -> f64 {
    let children: f64 = node["Plans"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|child| visits(child, table))
        .sum();
    if node["Relation Name"] != table || node["Node Type"] == "ModifyTable" {
        return children;
    }
    let rows = node["Actual Rows"].as_f64().expect("analysed scan");
    let loops = node["Actual Loops"].as_f64().expect("scan loop count");
    let filtered = node["Rows Removed by Filter"].as_f64().unwrap_or_default();
    children + (rows + filtered) * loops
}

async fn reap_plan(
    connection: &mut PgConnection,
    statement: &str,
    superseded: Option<&Uuid7>,
) -> Value {
    let (ids_type, ids) = superseded.map_or_else(
        || ("", String::new()),
        |id| ("uuid[], ", format!("ARRAY['{}'::uuid], ", id.as_str())),
    );
    run(
        connection,
        &format!(
            "PREPARE reap (text, text, bigint, bigint, text, bigint, {ids_type}text) AS {statement}"
        ),
    )
    .await;
    let plan = sqlx::query_scalar(AssertSqlSafe(format!(
        "EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON)
         EXECUTE reap('{active}', '{expired}', {millis}, 10000, '{kind}', {max}, {ids}'{idle}')",
        active = afd_state::sql::RUN_STATUS_ACTIVE,
        expired = afd_state::sql::RUN_STATUS_EXPIRED,
        millis = MS_PER_SEC,
        kind = af_wire::usage::LineKind::Runtime.as_str(),
        max = u32::MAX,
        idle = af_core::lane::status::IDLE,
    )))
    .fetch_one(&mut *connection)
    .await
    .expect("explain connection reap");
    let generic: bool = sqlx::query_scalar(
        "SELECT generic_plans = 1 AND custom_plans = 0 FROM pg_prepared_statements WHERE name = 'reap'",
    )
    .fetch_one(&mut *connection)
    .await
    .expect("prepared reaper");
    assert!(generic, "the reaper must use its generic plan");
    run(connection, "DEALLOCATE reap").await;
    plan
}

#[tokio::test]
async fn expired_connections_skip_unrelated_threads() {
    check_reap(REAP_EXPIRED, None).await;
}

#[tokio::test]
async fn superseded_connections_skip_unrelated_threads() {
    check_reap(REAP_SUPERSEDED, Some(mint_id())).await;
}

async fn check_reap(statement: &str, superseded: Option<Uuid7>) {
    let (database, db, tenant) = private_database().await;
    let mut connection = db.acquire().await.expect("a private connection");
    let host = superseded.clone().unwrap_or_else(mint_id);
    run(&mut connection, "BEGIN").await;
    seed_spread(&mut connection, &tenant, SPREADS[0]).await;
    let lane: Uuid7 = sqlx::query_scalar(SEED_REAP)
        .bind(&host)
        .bind(afd_state::sql::RUN_STATUS_EXPIRED)
        .fetch_one(&mut *connection)
        .await
        .expect("attach one lane");
    run(&mut connection, "ANALYZE loops.threads, loops.runs").await;
    run(&mut connection, "SET LOCAL ROLE api_runtime").await;
    run(&mut connection, FORCE_GENERIC).await;
    let plan = reap_plan(&mut connection, statement, superseded.as_ref()).await;
    let root = plan.pointer("/0/Plan").expect("root plan");
    assert_eq!(
        root["Actual Rows"].as_f64(),
        Some(2.0),
        "connection and lane"
    );
    let visited = visits(root, "threads");
    assert!(visits(root, "runs") < 1.0, "scanned settled runs: {root}");
    assert!(
        visited > 0.0 && visited <= 2.0,
        "expected only the lock and release of one thread, visited {visited}: {root}"
    );
    let released: bool = sqlx::query_scalar(
        "SELECT c.closed_at IS NOT NULL AND t.active_connection_id IS NULL
           FROM runner.connections c CROSS JOIN loops.threads t
          WHERE c.id = $1 AND t.id = $2",
    )
    .bind(&host)
    .bind(&lane)
    .fetch_one(&mut *connection)
    .await
    .expect("check the effects of EXPLAIN ANALYZE");
    assert!(
        released,
        "the host closed and its runless thread was released"
    );
    run(&mut connection, "ROLLBACK").await;
    drop(connection);
    db.close().await;
    database.cleanup().await;
}
