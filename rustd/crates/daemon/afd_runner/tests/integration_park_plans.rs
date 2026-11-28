//! The heartbeat's park reconcile reaches its threads through the partial index
//! `afd_db/schema/1820` builds for it, under the generic plan a prepared statement
//! settles on.
//!
//! sqlx prepares `CLEAR_DROPPED_PARKS` once per connection, and Postgres may
//! then plan it once for every runner. A partial index serves that plan only
//! when the statement's own predicate implies the index's whatever the binds
//! are, which `park_expires_at IS NOT NULL`, a literal in both, does. An index
//! whose predicate drifted from the statement's would leave every beat of
//! every runner reading each thread that runner was ever last on.
//!
//! The plan is asked of a database of this test's own, migrated from
//! `afd_db/schema/`, seeded with mostly unparked threads in a transaction that rolls
//! back, and analysed, so its statistics describe the spread and nothing else:
//! the shape `afd_turns`' `integration_list_plans/mod.rs` set. That suite asks
//! `EXPLAIN (GENERIC_PLAN)`, which cannot type every parameter; here the text
//! is prepared with the types sqlx binds and explained with generic plans
//! forced.
//! No planner switch is touched, so the index wins on cost or not at all.
//!
//! Marked `#[ignore]`; `make test-integration-rustd` runs it.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use afd_db::config::DbRole;
use afd_db::test_util::{
    FIXTURE_HTTP_EGRESS, FIXTURE_MODEL_REF, TenantSeed, TestDatabase, mint_id,
};
use afd_db::{Db, Migrator};
use afd_runner::sql::parked::CLEAR_DROPPED_PARKS;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::{AssertSqlSafe, PgConnection, Row as _};

/// The index under test.
const PARKED_INDEX: &str = "idx_threads_last_runner_id_parked";

/// The spreads the plan is asked against, as `(runners, threads per runner, one
/// thread in this many parked)`: a small fleet and a larger one, because the
/// choice between an index and a scan turns on how many rows are expected.
const SPREADS: [(i32, i32, i32); 2] = [(8, 125, 20), (40, 250, 50)];

/// The instant every seeded row is stamped at.
const SEEDED_AT: Timestamp = Timestamp::constant(1_700_000_000, 0);

/// Runners, a fleet per thread, and the threads, dealt round the runners, every
/// `$5`th parked: `$1` tenant, `$2` instant, `$3` runners, `$4` threads each, and
/// every fleet on model `$6` with network `$7`.
const SEED_SPREAD: &str = "
WITH workspace AS (
    INSERT INTO identity.workspaces (id, tenant_id, name, created_at)
    VALUES (uuidv7(), $1, 'park-plan', $2)
    RETURNING id
), runners AS (
    INSERT INTO runner.runners
      (id, host_id, token_hash, sandbox_tier, status, labels, network_policy,
       registry_allowlist, worker_count, last_seen_at, run_version, created_at, updated_at,
       platform_owned)
    SELECT uuidv7(), 'park-plan-' || r, 'park-plan-' || r, 'firecracker', 'active',
           '[]'::jsonb, 'deny_all_egress', '[]'::jsonb, 1, $2, 0, $2, $2, true
      FROM generate_series(1, $3) r
    RETURNING id
), ranked AS (
    SELECT id, row_number() OVER (ORDER BY id) - 1 AS rank FROM runners
), fleets AS (
    INSERT INTO fleet.fleets
      (id, workspace_id, tenant_id, name, status, model_ref, http_egress, package_domains,
       required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version,
       created_at, updated_at)
    SELECT uuidv7(), workspace.id, $1, 'park-plan-' || f, 'active', $6, $7, false, '{}',
           false, false, 1, $2, $2
      FROM workspace, generate_series(1, $3 * $4) f
    RETURNING id
), threads AS (
    SELECT id, row_number() OVER (ORDER BY id) - 1 AS n FROM fleets
)
INSERT INTO thread.threads
  (id, fleet_id, last_runner_id, fencing_token, run_expires_at, park_expires_at,
   created_at, updated_at)
SELECT threads.id, threads.id, ranked.id, 1, $2,
       CASE WHEN threads.n % $5 = 0 THEN $2 + interval '1 millisecond' END,
       $2, $2
  FROM threads JOIN ranked ON ranked.rank = threads.n % $3";

/// Refreshes the statistics the plan is costed from.
const ANALYZE_THREADS: &str = "ANALYZE thread.threads";

/// Plans every prepared statement once for all binds, as a cached plan does.
const FORCE_GENERIC: &str = "SET LOCAL plan_cache_mode = force_generic_plan";

/// The reconcile's text prepared with the types sqlx binds it with: the
/// runner and the listed fleets as uuids, the beat interval as an interval,
/// and whether the beat is closing.
const PREPARE_CLEAR: &str = "PREPARE clear_dropped_parks (uuid, uuid[], interval, boolean) AS ";

/// Its plan. The values are placeholders a generic plan never reads.
const EXPLAIN_CLEAR: &str = "EXPLAIN EXECUTE clear_dropped_parks \
('01890a5d-ac96-774b-bcce-b302099a80a1', '{}', '10 seconds', false)";

/// Drops the prepared text, which outlives the transaction.
const DEALLOCATE_CLEAR: &str = "DEALLOCATE clear_dropped_parks";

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

/// The reconcile's generic plan against one spread, which rolls back.
async fn generic_plan(
    db: &Db,
    tenant: &Uuid7,
    (runners, each, parked_one_in): (i32, i32, i32),
) -> String {
    let mut connection = db.acquire().await.expect("a private connection");
    run(&mut connection, "BEGIN").await;
    sqlx::query(SEED_SPREAD)
        .bind(tenant)
        .bind(SEEDED_AT.to_sqlx())
        .bind(runners)
        .bind(each)
        .bind(parked_one_in)
        .bind(FIXTURE_MODEL_REF)
        .bind(FIXTURE_HTTP_EGRESS)
        .execute(&mut *connection)
        .await
        .expect("the spread must insert");
    run(&mut connection, ANALYZE_THREADS).await;
    run(&mut connection, FORCE_GENERIC).await;
    run(
        &mut connection,
        &format!("{PREPARE_CLEAR}{CLEAR_DROPPED_PARKS}"),
    )
    .await;
    let plan = sqlx::raw_sql(AssertSqlSafe(EXPLAIN_CLEAR))
        .fetch_all(&mut *connection)
        .await
        .expect("the reconcile must be explainable")
        .iter()
        .map(|row| row.try_get::<String, _>(0).expect("a plan line is text"))
        .collect::<Vec<_>>()
        .join("\n");
    run(&mut connection, DEALLOCATE_CLEAR).await;
    run(&mut connection, "ROLLBACK").await;
    plan
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs live Postgres: make test-integration-rustd"]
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
