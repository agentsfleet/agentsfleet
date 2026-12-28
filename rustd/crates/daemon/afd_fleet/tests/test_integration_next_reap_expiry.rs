//! Live-database proof for `Runs::next_reap_expiry` `ExpirySnapshot` semantics,
//! including the exact `earliest == checked_at` boundary for closed connections.
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

use std::borrow::Cow;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_db::{
    Db, DbRole, Migrator,
    test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id},
};
use afd_fleet::run::Runs;
use afd_runner::{Runners, capacity::authority::Decision};

struct SeededScope {
    tenant: Uuid7,
    workspace: Uuid7,
    fleet: Uuid7,
    runner: Uuid7,
    connection: Uuid7,
}

async fn seed_fleet_entities(api_db: &Db, now: jiff::Timestamp) -> (Uuid7, Uuid7, Uuid7) {
    let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
    let mut conn = api_db.acquire().await.expect("api conn");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed workspace");
    FleetSeed::new(
        &fleet,
        &workspace,
        &tenant,
        afd_state::sql::FLEET_STATUS_ACTIVE,
    )
    .name("next-reap-expiry-fleet")
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("seed fleet");
    (tenant, workspace, fleet)
}

async fn open_host_connection(runners: &Runners, now: jiff::Timestamp) -> (Uuid7, Uuid7) {
    let enrolled = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Borrowed("next-reap-expiry-host"),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 1,
                },
                labels: Vec::new(),
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register runner");
    let prepared = match runners
        .prepare_connection(
            &enrolled.runner_id,
            enrolled.token.digest().clone(),
            None,
            None,
            now,
        )
        .await
        .expect("prepare host connection")
    {
        Decision::Allowed(prepared) => Some(prepared),
        Decision::Refused(_) => None,
    }
    .expect("host connection allowed");
    let confirmed = match runners
        .confirm_heartbeat(prepared)
        .await
        .expect("confirm host connection")
    {
        Decision::Allowed(confirmed) => Some(confirmed),
        Decision::Refused(_) => None,
    }
    .expect("host heartbeat confirmed");
    (enrolled.runner_id, confirmed.authority.connection().clone())
}

async fn insert_active_run(
    api_db: &Db,
    scope: &SeededScope,
    run_id: &Uuid7,
    active_connection_id: Option<&Uuid7>,
    expiry_offset_secs: i64,
) {
    let mut conn = api_db.acquire().await.expect("api conn");
    sqlx::query(
        "INSERT INTO loops.runs \
         (id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, \
          turn_id, turn_created_at, posture, provider, model, last_metered_at, fencing_token, \
          run_expires_at, status, created_at, updated_at) \
         VALUES ($1, $4, $2, $3, $4, $5, $6, $7, clock_timestamp(), 'platform', 'openai', \
                 'gpt-4o-mini', clock_timestamp() - interval '5 seconds', 1, \
                 clock_timestamp() + make_interval(secs => $8), $9, \
                 clock_timestamp() - interval '5 seconds', clock_timestamp())",
    )
    .bind(run_id)
    .bind(&scope.runner)
    .bind(active_connection_id)
    .bind(&scope.fleet)
    .bind(&scope.workspace)
    .bind(&scope.tenant)
    .bind(mint_id())
    .bind(expiry_offset_secs)
    .bind(afd_state::sql::RUN_STATUS_ACTIVE)
    .execute(&mut *conn)
    .await
    .expect("insert active run");
}

async fn verify_closed_connection_boundary(
    api_db: &Db,
    runners: &Runners,
    runs: &Runs,
    scope: &SeededScope,
) {
    // Open healthy runner connection with 0 active runs: `next_reap_expiry` stays None
    // so `ExpiryReaper` remains completely idle when no runs are active.
    let healthy_conn = runners
        .next_connection_expiry()
        .await
        .expect("probe open connection");
    assert!(healthy_conn.earliest.is_some() && !healthy_conn.is_due());
    let idle_runs = runs.next_reap_expiry().await.expect("probe idle runs");
    assert_eq!(idle_runs.earliest, None);
    assert!(!idle_runs.is_due());

    // An active run on the open healthy connection surfaces the connection's heartbeat expiry.
    let conn_run = mint_id();
    insert_active_run(api_db, scope, &conn_run, Some(&scope.connection), 45).await;
    let healthy_run = runs.next_reap_expiry().await.expect("probe healthy run");
    assert_eq!(healthy_run.earliest, healthy_conn.earliest);
    assert!(!healthy_run.is_due());

    // When a durable-task slice deadline is earlier than the connection heartbeat expiry,
    // `next_reap_expiry` surfaces `LEAST(heartbeat_expires_at, durable_task_execution_deadline_at)`.
    let early_deadline = clock::after(clock::now(), std::time::Duration::from_secs(10));
    sqlx::query("UPDATE loops.runs SET durable_task_execution_deadline_at = $2 WHERE id = $1")
        .bind(&conn_run)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(early_deadline))
        .execute(&mut *api_db.acquire().await.expect("api conn"))
        .await
        .expect("set earlier durable task deadline");
    let task_run = runs
        .next_reap_expiry()
        .await
        .expect("probe durable task deadline");
    assert!(
        task_run
            .earliest
            .expect("earlier task deadline")
            .duration_since(early_deadline)
            .abs()
            < jiff::SignedDuration::from_millis(50)
    );
    assert!(!task_run.is_due());

    // Closing the connection makes `next_reap_expiry` emit `statement_timestamp()` so
    // `earliest == checked_at`, which must be due under the inclusive `<=` comparison.
    sqlx::query("UPDATE runner.connections SET closed_at = clock_timestamp() WHERE id = $1")
        .bind(&scope.connection)
        .execute(&mut *api_db.acquire().await.expect("api conn"))
        .await
        .expect("close connection");
    let closed_snap = runs
        .next_reap_expiry()
        .await
        .expect("probe run on closed connection");
    assert_eq!(closed_snap.earliest, Some(closed_snap.checked_at));
    assert!(closed_snap.is_due());
    assert_eq!(
        runs.reap_expired_runs().await.expect("reap closed run"),
        vec![scope.fleet.clone()]
    );
}

async fn verify_connectionless_deadlines(api_db: &Db, runs: &Runs, scope: &SeededScope) {
    let run_id = mint_id();
    insert_active_run(api_db, scope, &run_id, None, 60).await;
    let future = runs.next_reap_expiry().await.expect("probe future run");
    assert!(future.earliest.is_some() && !future.is_due());

    sqlx::query(
        "UPDATE loops.runs SET run_expires_at = clock_timestamp() - interval '1 second' WHERE id = $1",
    )
    .bind(&run_id)
    .execute(&mut *api_db.acquire().await.expect("api conn"))
    .await
    .expect("expire connectionless run");
    let overdue = runs.next_reap_expiry().await.expect("probe overdue run");
    assert!(overdue.is_due());
    assert_eq!(
        runs.reap_expired_runs().await.expect("reap overdue run"),
        vec![scope.fleet.clone()]
    );
    let empty = runs.next_reap_expiry().await.expect("probe empty runs");
    assert_eq!(empty.earliest, None);
    assert!(!empty.is_due());
}

#[tokio::test]
async fn test_integration_next_reap_expiry_closed_connection_and_deadline_boundaries() {
    let lane = TestDatabase::create().await;
    let migrator = lane.open(DbRole::Migrator, &[]).await;
    Migrator::new()
        .run(&migrator)
        .await
        .expect("migrate private db");
    migrator.close().await;

    let api_db = lane.open(DbRole::Api, &[]).await;
    let runners = Runners::new(api_db.clone(), Entropy::new());
    let runs = Runs::new(
        api_db.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let now = clock::now();
    let (tenant, workspace, fleet) = seed_fleet_entities(&api_db, now).await;
    let (runner, connection) = open_host_connection(&runners, now).await;
    let scope = SeededScope {
        tenant,
        workspace,
        fleet,
        runner,
        connection,
    };

    verify_closed_connection_boundary(&api_db, &runners, &runs, &scope).await;
    verify_connectionless_deadlines(&api_db, &runs, &scope).await;

    api_db.close().await;
    lane.cleanup().await;
}
