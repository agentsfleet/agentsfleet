//! A host can disappear while a new worker takes over one of its threads.
//! Wait for the database lock before committing the handoff so the sweep has
//! already found the old owner when the replacement becomes visible.

mod reconnect;

use std::sync::Arc;

use af_core::id::Uuid7;
use afd_db::test_util::{WalletSeed, mint_id};
use afd_runner::{ConnectionReapSummary, Runners};
use sqlx::{Connection as _, PgConnection};
use tokio::{sync::Barrier, task::JoinSet};

use super::fixture::{HeartbeatFixture, TEST_RUN_NANOS_PER_SEC};
use super::open_connection;

const WORKERS: usize = 100;

#[derive(Clone, Copy)]
enum LostHost {
    Expired,
    Superseded,
}

impl LostHost {
    async fn sweep(self, runners: &Runners, old: &Uuid7) -> ConnectionReapSummary {
        match self {
            Self::Expired => {
                runners
                    .reap_expired_connections(TEST_RUN_NANOS_PER_SEC)
                    .await
            }
            Self::Superseded => {
                runners
                    .reap_superseded_connections(std::slice::from_ref(old), TEST_RUN_NANOS_PER_SEC)
                    .await
            }
        }
        .expect("reap lost host")
    }
}

#[tokio::test]
async fn expiry_keeps_the_replacement_and_bills_each_lost_run_once() {
    let _guard = super::EXPIRY.lock().await;
    let fixture = HeartbeatFixture::create(3).await;
    let other = HeartbeatFixture::create(1).await;
    let healthy = open_connection(&other, None).await;
    let old = open_connection(&fixture, None).await;
    let host = old.authority.connection();
    let attempts = fixture.seed_attempts(host, 3, 12).await;
    sqlx::query(
        "UPDATE runner.connections SET heartbeat_expires_at = now() - interval '1 second'
          WHERE id = $1",
    )
    .bind(host)
    .execute(&mut *fixture.db.acquire().await.expect("fixture connection"))
    .await
    .expect("expire the old host");
    check_cleanup(
        &fixture,
        LostHost::Expired,
        host,
        healthy.authority.connection(),
        &attempts,
    )
    .await;
    fixture.cleanup().await;
    other.cleanup().await;
}

#[tokio::test]
async fn restart_keeps_the_replacement_and_bills_each_lost_run_once() {
    let fixture = HeartbeatFixture::create(3).await;
    let old = open_connection(&fixture, None).await;
    let host = old.authority.connection();
    let attempts = fixture.seed_attempts(host, 3, 12).await;
    let healthy = open_connection(&fixture, None).await;
    assert_eq!(healthy.superseded_connections, std::slice::from_ref(host));
    check_cleanup(
        &fixture,
        LostHost::Superseded,
        host,
        healthy.authority.connection(),
        &attempts,
    )
    .await;
    fixture.cleanup().await;
}

async fn prepare_charges(fixture: &HeartbeatFixture, old: &Uuid7, detached: &Uuid7) {
    let mut conn = fixture.db.acquire().await.expect("fixture connection");
    WalletSeed::new(&fixture.tenant, 1_000_000)
        .insert(&mut *conn)
        .await
        .expect("fund wallet");
    // Fix the unmetered tail relative to the actual cutoff, independent of scheduling.
    let count = sqlx::query(
        "UPDATE loops.runs r
            SET last_metered_at = LEAST(c.heartbeat_expires_at, c.closed_at) - interval '5 seconds'
           FROM runner.connections c WHERE r.active_connection_id = c.id AND c.id = $1",
    )
    .bind(old)
    .execute(&mut *conn)
    .await
    .expect("set five seconds of unmetered usage")
    .rows_affected();
    assert_eq!(count, 3);
    sqlx::query(
        "UPDATE loops.threads SET active_connection_id = NULL, active_run_id = NULL, status = $2
          WHERE id = $1",
    )
    .bind(detached)
    .bind(af_core::lane::status::IDLE)
    .execute(&mut *conn)
    .await
    .expect("only the active run still points to the old host");
}

async fn reassign(conn: &mut PgConnection, previous: &Uuid7, healthy: &Uuid7, new_run: &Uuid7) {
    let changed = sqlx::query(
        "WITH replacement AS (
            INSERT INTO loops.runs (
                id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id,
                turn_id, turn_created_at, posture, provider, model, last_metered_at,
                fencing_token, run_expires_at, status, created_at, updated_at)
            SELECT $1, r.thread_id, c.runner_id, c.id, r.fleet_id, r.workspace_id, r.tenant_id,
                   r.turn_id, r.turn_created_at, r.posture, r.provider, r.model, now(),
                   r.fencing_token + 1, c.heartbeat_expires_at, r.status, now(), now()
              FROM loops.runs r CROSS JOIN runner.connections c WHERE r.id = $2 AND c.id = $3
            RETURNING *
         )
         UPDATE loops.threads t SET active_run_id = r.id, active_connection_id = r.active_connection_id,
                last_runner_id = r.runner_id, fencing_token = r.fencing_token, run_expires_at = r.run_expires_at
           FROM replacement r WHERE t.id = r.thread_id AND t.active_run_id = $2",
    )
    .bind(new_run)
    .bind(previous)
    .bind(healthy)
    .execute(conn)
    .await
    .expect("hold the handoff until the cleanup is waiting")
    .rows_affected();
    assert_eq!(changed, 1);
}

async fn wait_for_sweep(probe: &mut PgConnection, holder: i32) {
    while !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
    )
    .bind(holder)
    .fetch_one(&mut *probe)
    .await
    .expect("observe blocked cleanup")
    {
        tokio::task::yield_now().await;
    }
}

async fn race(
    fixture: &HeartbeatFixture,
    loss: LostHost,
    old: &Uuid7,
    previous: &Uuid7,
    healthy: &Uuid7,
    new_run: &Uuid7,
) {
    let mut owner = fixture.db.acquire().await.expect("handoff connection");
    let mut probe = fixture.db.acquire().await.expect("lock observer");
    let mut tx = owner.begin().await.expect("begin handoff");
    let pid = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("handoff backend");
    reassign(&mut tx, previous, healthy, new_run).await;

    let barrier = Arc::new(Barrier::new(WORKERS));
    let mut tasks = JoinSet::new();
    for _ in 0..WORKERS {
        let (runners, host, start) = (fixture.runners.clone(), old.clone(), Arc::clone(&barrier));
        tasks.spawn(async move {
            start.wait().await;
            loss.sweep(&runners, &host).await.attempts_reaped
        });
    }
    let completed = async {
        let mut total = 0;
        while let Some(result) = tasks.join_next().await {
            total += result.expect("cleanup task");
        }
        total
    };
    tokio::pin!(completed);
    tokio::select! {
        () = wait_for_sweep(&mut probe, pid) => {},
        total = &mut completed => panic!("all sweeps finished before the handoff ({total} attempts)"),
    }
    tx.commit().await.expect("publish replacement");
    assert_eq!(completed.await, 3);
}

async fn check_cleanup(
    fixture: &HeartbeatFixture,
    loss: LostHost,
    old: &Uuid7,
    healthy: &Uuid7,
    attempts: &[(Uuid7, Uuid7)],
) {
    let [(detached, _), (held, previous), (released, _)] = attempts else {
        panic!("expected three active runs");
    };
    prepare_charges(fixture, old, detached).await;
    let new_run = mint_id();
    race(fixture, loss, old, previous, healthy, &new_run).await;
    let replay = loss.sweep(&fixture.runners, old).await;
    assert_eq!(replay.attempts_reaped, 0);
    assert_eq!(replay.fleets, Vec::<Uuid7>::new());
    let mut conn = fixture.db.acquire().await.expect("check durable state");
    let ownership: (bool, bool, bool) = sqlx::query_as(
        "SELECT c.closed_at IS NOT NULL,
                t.active_run_id IS NULL AND t.active_connection_id IS NULL AND t.status = $6,
                h.active_run_id = r.id AND h.active_connection_id = $4 AND h.fencing_token = 2
                    AND h.status = $7 AND r.active_connection_id = $4 AND r.status = $8
                    AND r.settled_at IS NULL AND r.billed_at IS NULL AND live.closed_at IS NULL
           FROM runner.connections c, loops.threads t, loops.threads h, loops.runs r, runner.connections live
          WHERE c.id = $1 AND t.id = $2 AND h.id = $3 AND live.id = $4 AND r.id = $5",
    )
    .bind(old).bind(released).bind(held).bind(healthy).bind(&new_run)
    .bind(af_core::lane::status::IDLE).bind(af_core::lane::status::RUNNING)
    .bind(afd_state::sql::RUN_STATUS_ACTIVE)
    .fetch_one(&mut *conn).await.expect("read released and transferred threads");
    assert_eq!(ownership, (true, true, true));
    check_billing(&mut conn, &fixture.tenant, old).await;
}

async fn check_billing(conn: &mut PgConnection, tenant: &Uuid7, old: &Uuid7) {
    let billed: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(DISTINCT r.id), (SELECT count(*) FROM billing.usage_events WHERE tenant_id = $1),
                w.balance_nanos
           FROM billing.wallets w
           LEFT JOIN billing.usage_events e ON e.tenant_id = w.tenant_id AND e.kind = $2
           LEFT JOIN loops.runs r ON r.id = e.run_id AND r.active_connection_id = $3
                AND r.status = $4 AND r.billed_at IS NOT NULL AND r.settled_at IS NOT NULL
                AND e.runtime_ms = 5000 AND e.charged_nanos = 50000
          WHERE w.tenant_id = $1 GROUP BY w.balance_nanos",
    )
    .bind(tenant).bind(af_wire::usage::LineKind::Runtime.as_str())
    .bind(old).bind(afd_state::sql::RUN_STATUS_EXPIRED)
    .fetch_one(conn).await.expect("read runtime entries and wallet");
    assert_eq!(billed, (3, 3, 850_000));
}
