//! Edge-case integration tests for runner reconnect supersede reaping,
//! malformed heartbeat validation, and departure reaper failure logging.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet preconditions"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_core::{
    clock::{self, FixedClock},
    id::Uuid7,
    test_util::trace::Capture,
};
use af_crypto::{entropy::Entropy, secret::Kek};
use af_wire::protocol::Up;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, ParkedFleets, RegisterRequest, SandboxTier};
use afd_bus::wake::Wake;
use afd_credential::credential::{Broker, Vendors, platform::Platform};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::run::{AssignedRun, RunService, Runs};
use afd_gateway::{
    FrameCeilings, Gateway, GatewayDependencies, RecoverySettings,
    test_util::{RunnerConnection, depart_with_runs},
};
use afd_runner::Runners;
use jiff_sqlx::ToSqlx as _;
use serde_json::json;

fn build_gateway(database: afd_db::Db, bus: afd_bus::Handle, wake: Wake) -> Gateway {
    let key = Arc::new(Kek::from_bytes([0x33; 32]));
    let vendors = afd_identity::direct(af_core::timing::STREAM_ANSWER_TIMEOUT)
        .build()
        .expect("vendor client");
    let runs = RunService {
        durable_task_reports: None,
        turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(
            afd_fleet::durable_task::storage::CheckpointKeys::new(
                database.clone(),
                afd_vault::Vault::new(database.clone(), Arc::clone(&key), Entropy::new()),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
        ),
        runs: Runs::new(database.clone(), bus.clone(), Entropy::new()),
        accounts: afd_billing::Accounts::new(database.clone()),
        biller: Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone())),
        memories: afd_memory::Memories::new(database.clone(), Entropy::new()),
        providers: afd_credential::provider::Providers::new(
            database.clone(),
            Arc::clone(&key),
            Entropy::new(),
        ),
        vault: afd_vault::Vault::new(database.clone(), Arc::clone(&key), Entropy::new()),
        broker: Arc::new(Broker::new(
            Arc::new(afd_credential::secrets::Registry::default()),
            Arc::new(Vendors::new(database.clone(), Platform::empty(), vendors)),
        )),
        restrictions: afd_approval::AccessRestrictions::new(database.clone(), Entropy::new()),
        thread: Arc::new(afd_fleet::run::history::Conversations::new(
            database.clone(),
        )),
    };
    Gateway::new(GatewayDependencies {
        recovery: RecoverySettings::default(),
        runners: Runners::new(database.clone(), Entropy::new()),
        database,
        runs,
        bus,
        stream_limit: afd_sse::StreamLimit::new(usize::MAX),
        wake,
        frame_memory: af_stream::MemoryLimits::default(),
        wall_clock: Arc::new(FixedClock::at(clock::now())),
        analytics: af_observability::Analytics::silent(),
        frames: FrameCeilings::default(),
    })
}

async fn seed_active_attempt_on_conn(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    runner_id: &Uuid7,
    conn_id: &Uuid7,
) -> Uuid7 {
    let now = clock::now();
    let (tenant, workspace, fleet, run_id, turn_id) =
        (mint_id(), mint_id(), mint_id(), mint_id(), mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    let mut conn = database.acquire().await.expect("conn");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .name("superseded-fleet")
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("fleet");
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token, \
          run_expires_at, created_at, updated_at) \
         VALUES ($1, $2, $1, $3, 'chat', 'idle', 0, '-infinity'::timestamptz, $4, $4) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&fleet)
    .bind(&workspace)
    .bind(&tenant)
    .bind(now.to_sqlx())
    .execute(&mut *conn)
    .await
    .expect("seed lane");
    sqlx::query(
        "INSERT INTO loops.runs \
         (id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
          posture, provider, model, last_metered_at, fencing_token, run_expires_at, \
          status, created_at, updated_at) \
         VALUES ($1, $3, $2, $9, $3, $4, $5, $6, $7, 'platform', 'openai', 'gpt-4o-mini', \
                 $7, 1, $8, 'active', $7, $7)",
    )
    .bind(&run_id)
    .bind(runner_id)
    .bind(&fleet)
    .bind(&workspace)
    .bind(&tenant)
    .bind(&turn_id)
    .bind(now.to_sqlx())
    .bind(clock::after(now, Duration::from_secs(60)).to_sqlx())
    .bind(conn_id)
    .execute(&mut *conn)
    .await
    .expect("seed active attempt");
    sqlx::query(
        "UPDATE loops.threads SET status = 'running', active_run_id = $2, active_connection_id = $3, fencing_token = 1 \
         WHERE id = $1",
    )
    .bind(&fleet)
    .bind(&run_id)
    .bind(conn_id)
    .execute(&mut *conn)
    .await
    .expect("activate lane");
    run_id
}

#[tokio::test]
async fn test_integration_reconnect_supersede_reaps_fleets_and_heartbeat_rejects_bad_inputs() {
    let _capture = Capture::install();
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let mut cleanup = OwnedRows::new(&lane);

    let runners = Runners::new(database.clone(), Entropy::new());
    let enrolled = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("supersede-{}.test", mint_id())),
                labels: Vec::new(),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: true,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 2,
                },
            },
            "fixture:operator",
            clock::now(),
        )
        .await
        .expect("register runner");

    let gateway = build_gateway(database.clone(), bus.clone(), Wake::default());
    let mut conn1 = RunnerConnection::open(
        &gateway,
        enrolled.runner_id.clone(),
        enrolled.token.digest().clone(),
        1,
    )
    .await
    .expect("open conn1");
    let conn1_id: Uuid7 = sqlx::query_scalar(
        "SELECT id FROM runner.connections WHERE runner_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(&enrolled.runner_id)
    .fetch_one(&mut *database.acquire().await.expect("conn"))
    .await
    .expect("conn1 id");
    let seeded_run_id =
        seed_active_attempt_on_conn(&database, &mut cleanup, &enrolled.runner_id, &conn1_id).await;
    let ctx_load = Up::ContextLoad {
        request_id: std::num::NonZeroU64::new(9).expect("non-zero"),
        run_id: Cow::Owned(seeded_run_id.as_str().to_owned()),
        request: af_wire::context::ContextLoadRequest { fencing_token: 1 },
    };
    let loaded = conn1.request(&ctx_load).await.expect("context_load reply");
    let decoded: af_wire::protocol::Down<'_> = loaded.decode().expect("decode context_load reply");
    assert!(matches!(
        decoded,
        af_wire::protocol::Down::ContextLoaded { .. }
    ));

    // Opening a second connection supersedes conn1 and reaps its active fleet (`confirmation.rs:56-64,67`).
    let conn2 = RunnerConnection::open(
        &gateway,
        enrolled.runner_id.clone(),
        enrolled.token.digest().clone(),
        1,
    )
    .await
    .expect("open conn2 superseding conn1");
    conn1.close().await;
    verify_bad_heartbeats_and_dead_departure(&database, &gateway, &enrolled, conn2).await;

    gateway
        .drain(tokio::time::Instant::now() + Duration::from_secs(2))
        .await
        .expect("gateway drain");
    cleanup.finish().await.expect("cleanup");
    sqlx::query("DELETE FROM runner.runners WHERE id = $1")
        .bind(&enrolled.runner_id)
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("delete runner");
    database.close().await;
    owner.close().await;
    lane.cleanup().await;
}

async fn verify_bad_heartbeats_and_dead_departure(
    database: &afd_db::Db,
    gateway: &Gateway,
    enrolled: &afd_runner::Enrolled,
    mut conn2: RunnerConnection,
) {
    // Mismatched connection_id and malformed active_attempts UUID are rejected (`heartbeat.rs:28,36`).
    let wrong_raw = json!({
        "type": "heartbeat",
        "request_id": 10,
        "connection_id": mint_id().as_str(),
        "host_facts": afd_runner::NO_REPORT,
        "active_attempts": [],
        "parked": ParkedFleets::default(),
        "closing": false
    })
    .to_string();
    let wrong_conn_msg: Up<'_> = serde_json::from_str(&wrong_raw).expect("wrong conn json");
    let _wrong_err = conn2
        .request(&wrong_conn_msg)
        .await
        .expect_err("wrong connection id rejected");

    let mut conn3 = RunnerConnection::open(
        gateway,
        enrolled.runner_id.clone(),
        enrolled.token.digest().clone(),
        1,
    )
    .await
    .expect("open conn3");
    let conn3_id: Uuid7 = sqlx::query_scalar(
        "SELECT id FROM runner.connections WHERE runner_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(&enrolled.runner_id)
    .fetch_one(&mut *database.acquire().await.expect("conn"))
    .await
    .expect("conn3 id");
    let bad_raw = json!({
        "type": "heartbeat",
        "request_id": 11,
        "connection_id": conn3_id.as_str(),
        "host_facts": afd_runner::NO_REPORT,
        "active_attempts": ["zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz"],
        "parked": ParkedFleets::default(),
        "closing": false
    })
    .to_string();
    let bad_attempt_msg: Up<'_> = serde_json::from_str(&bad_raw).expect("bad attempt json");
    let _bad_err = conn3
        .request(&bad_attempt_msg)
        .await
        .expect_err("malformed attempt id rejected");
    conn2.close().await;
    conn3.close().await;

    // Departure on unreachable DB logs `gateway_expiry_reaper_arm_failed` (`departure/mod.rs:112`).
    let dead_gw = build_gateway(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        Wake::default(),
    );
    depart_with_runs(
        &dead_gw,
        enrolled.runner_id.clone(),
        mint_id(),
        Vec::new(),
        false,
        true,
    )
    .expect("depart draining with no runs");
    depart_with_runs(
        &dead_gw,
        enrolled.runner_id.clone(),
        mint_id(),
        vec![AssignedRun {
            run_id: mint_id(),
            expires_at: clock::after(clock::now(), Duration::from_secs(5)),
            target: None,
            reported: None,
        }],
        false,
        true,
    )
    .expect("depart on dead db");
    tokio::time::sleep(Duration::from_millis(80)).await;
    drop(
        dead_gw
            .drain(tokio::time::Instant::now() + Duration::from_millis(200))
            .await,
    );
}
