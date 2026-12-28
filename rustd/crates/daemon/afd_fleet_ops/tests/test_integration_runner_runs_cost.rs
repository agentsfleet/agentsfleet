//! `RunnerRunHistory::list` executes as one autocommit CTE over a single MVCC
//! snapshot: 1 SQL statement, 0 explicit transactions, and 1 pool acquire across
//! empty, missing, paginated, filtered, and invalid-cursor paths.
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::error_code;
use af_core::id::Uuid7;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database, transactions_begun};
use afd_db::test_util::{FleetSeed, TenantSeed, WorkspaceSeed, mint_id};
use afd_fleet_ops::RunnerRunHistory;
use afd_state::sql::FLEET_STATUS_ACTIVE;

struct CostFixture {
    db: Db,
    owner: Db,
    tenant: Uuid7,
    ws_a: Uuid7,
    ws_b: Uuid7,
    fleet_a: Uuid7,
    fleet_b: Uuid7,
    runner_full: Uuid7,
    runner_empty: Uuid7,
    run_1: Uuid7,
    run_2: Uuid7,
    run_3: Uuid7,
}

async fn seed_cost_fixture(db: &Db, owner: Db) -> CostFixture {
    let fx = CostFixture {
        db: db.clone(),
        owner,
        tenant: mint_id(),
        ws_a: mint_id(),
        ws_b: mint_id(),
        fleet_a: mint_id(),
        fleet_b: mint_id(),
        runner_full: mint_id(),
        runner_empty: mint_id(),
        run_1: mint_id(),
        run_2: mint_id(),
        run_3: mint_id(),
    };
    let mut conn = db.acquire().await.expect("conn");
    TenantSeed::new(&fx.tenant)
        .name("runner-runs-cost")
        .insert(&mut *conn)
        .await
        .expect("tenant");
    for (ws, name) in [(&fx.ws_a, "ws-a"), (&fx.ws_b, "ws-b")] {
        WorkspaceSeed::new(ws, &fx.tenant)
            .name(name)
            .insert(&mut *conn)
            .await
            .expect("workspace");
    }
    for (fleet, ws, name) in [
        (&fx.fleet_a, &fx.ws_a, "Alpha"),
        (&fx.fleet_b, &fx.ws_b, "Beta"),
    ] {
        FleetSeed::new(fleet, ws, &fx.tenant, FLEET_STATUS_ACTIVE)
            .name(name)
            .insert(&mut *conn)
            .await
            .expect("fleet");
    }
    for (runner, tag) in [(&fx.runner_full, "full"), (&fx.runner_empty, "empty")] {
        sqlx::query(
            "INSERT INTO runner.runners \
               (id, host_id, token_hash, sandbox_tier, status, labels, network_policy, \
                registry_allowlist, worker_count, run_version, durable_tasks_enabled, \
                last_seen_at, created_at, updated_at, platform_owned) \
             VALUES ($1, $2, $3, 'firecracker', 'active', '[]'::jsonb, 'deny_all_egress', \
                     '[]'::jsonb, 1, 0, true, now(), now(), now(), true)",
        )
        .bind(runner)
        .bind(format!("host-{tag}-{runner}"))
        .bind(format!("hash-{tag}-{runner}"))
        .execute(&mut *conn)
        .await
        .expect("runner");
    }
    for (run, fleet, ws, offset_ms) in [
        (&fx.run_1, &fx.fleet_a, &fx.ws_a, 300_i32),
        (&fx.run_2, &fx.fleet_a, &fx.ws_a, 200_i32),
        (&fx.run_3, &fx.fleet_b, &fx.ws_b, 100_i32),
    ] {
        sqlx::query(
            "INSERT INTO loops.runs \
               (id, thread_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, \
                turn_created_at, posture, provider, model, last_metered_at, fencing_token, \
                run_expires_at, status, created_at, updated_at) \
             VALUES ($1, $2, $3, $2, $4, $5, $6, now(), 'platform', 'anthropic', 'model-a', \
                     now(), 1, now(), 'reported', now() - make_interval(secs => $7 / 1000.0), now())",
        )
        .bind(run)
        .bind(fleet)
        .bind(&fx.runner_full)
        .bind(ws)
        .bind(&fx.tenant)
        .bind(mint_id())
        .bind(offset_ms)
        .execute(&mut *conn)
        .await
        .expect("run");
    }
    fx
}

async fn measure_ok(
    fx: &CostFixture,
    history: &RunnerRunHistory,
    runner: &Uuid7,
    workspace: Option<&Uuid7>,
    fleet: Option<&str>,
    cursor: Option<&Uuid7>,
    limit: u32,
) -> afd_api_wire::operator::RunnerRunsResponse<'static> {
    let acq_before = fx.db.acquires();
    let tx_before = transactions_begun(&fx.owner).await;
    let window = Window::open(&fx.owner).await;
    let res = history
        .list(&fx.tenant, runner, workspace, fleet, cursor, limit)
        .await
        .expect("list succeeds");
    let ran = window.close().await;
    let tx_after = transactions_begun(&fx.owner).await;
    assert_eq!(fx.db.acquires() - acq_before, 1, "1 pool acquire");
    assert_eq!(tx_after - tx_before, 0, "0 explicit transactions");
    assert_eq!(
        ran.total(),
        1,
        "1 autocommit CTE statement (stmts={:?})",
        ran.statements()
    );
    res
}

async fn measure_err(
    fx: &CostFixture,
    history: &RunnerRunHistory,
    runner: &Uuid7,
    workspace: Option<&Uuid7>,
    fleet: Option<&str>,
    cursor: Option<&Uuid7>,
) -> afd_fleet_ops::Error {
    let acq_before = fx.db.acquires();
    let tx_before = transactions_begun(&fx.owner).await;
    let window = Window::open(&fx.owner).await;
    let err = history
        .list(&fx.tenant, runner, workspace, fleet, cursor, 10)
        .await
        .expect_err("list refuses");
    let ran = window.close().await;
    let tx_after = transactions_begun(&fx.owner).await;
    assert_eq!(fx.db.acquires() - acq_before, 1, "1 pool acquire");
    assert_eq!(tx_after - tx_before, 0, "0 explicit transactions");
    assert_eq!(
        ran.total(),
        1,
        "1 autocommit CTE statement (stmts={:?})",
        ran.statements()
    );
    err
}

#[tokio::test]
async fn runner_runs_page_runs_as_one_autocommit_cte_across_all_paths() {
    let (lane, owner) = counted_database().await;
    let db = lane.open(DbRole::Api, &[]).await;
    let fx = seed_cost_fixture(&db, owner).await;
    let history = RunnerRunHistory::new(db.clone());

    // 1. Unfiltered first page + cursor pagination + cursor on oldest row (empty tail, total=3).
    let page1 = measure_ok(&fx, &history, &fx.runner_full, None, None, None, 2).await;
    assert_eq!(page1.total, 3);
    assert_eq!(page1.items.len(), 2);
    assert_eq!(page1.next_cursor.as_deref(), Some(fx.run_2.as_str()));

    let page2 = measure_ok(
        &fx,
        &history,
        &fx.runner_full,
        None,
        None,
        Some(&fx.run_2),
        2,
    )
    .await;
    assert_eq!(page2.total, 3);
    assert_eq!(page2.items.len(), 1);
    assert_eq!(
        page2.items.first().expect("run 1").id.as_ref(),
        fx.run_1.as_str()
    );
    assert_eq!(page2.next_cursor, None);

    let tail = measure_ok(
        &fx,
        &history,
        &fx.runner_full,
        None,
        None,
        Some(&fx.run_1),
        2,
    )
    .await;
    assert_eq!(
        (tail.total, tail.items.len(), tail.next_cursor),
        (3, 0, None)
    );

    // 2. Workspace filter + fleet name filter + fleet id filter.
    let ws_page = measure_ok(
        &fx,
        &history,
        &fx.runner_full,
        Some(&fx.ws_a),
        None,
        None,
        10,
    )
    .await;
    assert_eq!((ws_page.total, ws_page.items.len()), (2, 2));

    let name_page = measure_ok(
        &fx,
        &history,
        &fx.runner_full,
        None,
        Some("alpha"),
        None,
        10,
    )
    .await;
    assert_eq!((name_page.total, name_page.items.len()), (2, 2));

    let fleet_id_str = fx.fleet_b.to_string();
    let id_page = measure_ok(
        &fx,
        &history,
        &fx.runner_full,
        None,
        Some(fleet_id_str.as_str()),
        None,
        10,
    )
    .await;
    assert_eq!((id_page.total, id_page.items.len()), (1, 1));

    // 3. Existing runner with 0 runs -> sentinel row -> empty page, total=0.
    let empty = measure_ok(&fx, &history, &fx.runner_empty, None, None, None, 10).await;
    assert_eq!(
        (empty.total, empty.items.len(), empty.next_cursor),
        (0, 0, None)
    );

    // 4. Missing runner -> 0 rows -> 404 runner_not_found (even when an unknown cursor is passed).
    let missing = measure_err(&fx, &history, &mint_id(), None, None, Some(&mint_id())).await;
    assert_eq!(missing.code(), error_code::RUNNER_NOT_FOUND);

    // 5. Invalid cursor and filter-mismatched cursor -> 400 cursor_invalid.
    let unknown_cursor =
        measure_err(&fx, &history, &fx.runner_full, None, None, Some(&mint_id())).await;
    assert_eq!(unknown_cursor.code(), error_code::INVALID_REQUEST);

    let mismatched_cursor = measure_err(
        &fx,
        &history,
        &fx.runner_full,
        Some(&fx.ws_b),
        None,
        Some(&fx.run_2),
    )
    .await;
    assert_eq!(mismatched_cursor.code(), error_code::INVALID_REQUEST);

    fx.owner.close().await;
    db.close().await;
    lane.cleanup().await;
}
