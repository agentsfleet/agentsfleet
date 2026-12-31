//! A committed assignment whose frame cannot reach the writer is released back
//! to its queue immediately rather than left to lapse on a silent runner.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet preconditions"
)]

use std::borrow::Cow;
use std::sync::Arc;

use af_core::{
    clock::{self, FixedClock},
    error_code,
    id::Uuid7,
    test_util::trace::Capture,
};
use af_crypto::{entropy::Entropy, secret::Kek};
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_bus::wake::Wake;
use afd_credential::credential::{Broker, Vendors, platform::Platform};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::run::{RunService, Runs};
use afd_gateway::{
    FrameCeilings, Gateway, GatewayDependencies, RecoverySettings, test_util::RunnerConnection,
};
use afd_runner::Runners;
use afd_vault::{Kind, Vault};
use jiff_sqlx::ToSqlx as _;
use serde_json::json;

fn build_gateway(database: afd_db::Db, bus: afd_bus::Handle, key: &Arc<Kek>) -> Gateway {
    let vendors = afd_identity::direct(af_core::timing::STREAM_ANSWER_TIMEOUT)
        .build()
        .expect("vendor client");
    let runs = RunService {
        durable_task_reports: None,
        turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(
            afd_fleet::durable_task::storage::CheckpointKeys::new(
                database.clone(),
                Vault::new(database.clone(), Arc::clone(key), Entropy::new()),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
        ),
        runs: Runs::new(database.clone(), bus.clone(), Entropy::new()),
        accounts: afd_billing::Accounts::new(database.clone()),
        biller: Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone())),
        memories: afd_memory::Memories::new(database.clone(), Entropy::new()),
        providers: afd_credential::provider::Providers::new(
            database.clone(),
            Arc::clone(key),
            Entropy::new(),
        ),
        vault: Vault::new(database.clone(), Arc::clone(key), Entropy::new()),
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
        wake: Wake::default(),
        frame_memory: af_stream::MemoryLimits::default(),
        wall_clock: Arc::new(FixedClock::at(clock::now())),
        analytics: af_observability::Analytics::silent(),
        frames: FrameCeilings::default(),
    })
}

async fn seed_ready_fleet(
    database: &afd_db::Db,
    key: &Arc<Kek>,
    cleanup: &mut OwnedRows,
    tag: &str,
) -> Uuid7 {
    let now = clock::now();
    let (tenant, workspace, fleet, turn_id, model_id) =
        (mint_id(), mint_id(), mint_id(), mint_id(), mint_id());
    let model_name = format!("undelivered-model-{model_id}");
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record("DELETE FROM model.platform_models WHERE id = $1", &model_id);
    let mut conn = database.acquire().await.expect("seed connection");
    afd_db::test_util::ModelSeed::new(&model_id, "openai", &model_name, 128_000)
        .insert(&mut *conn)
        .await
        .expect("seed platform model");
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
        .name("undelivered-fleet")
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("fleet");
    drop(conn);

    let vault = Vault::new(database.clone(), Arc::clone(key), Entropy::new());
    let name = afd_vault::SecretName::parse("openai").expect("valid secret name");
    let raw = serde_json::value::RawValue::from_string(
        json!({"provider": "openai", "api_key": "sk-fixture-undelivered-release"}).to_string(),
    )
    .expect("raw json");
    let body = afd_vault::SecretBody::parse(&raw, Kind::ProviderKey).expect("valid body");
    vault
        .create(&workspace, &name, &body, now)
        .await
        .expect("store provider key");

    let providers =
        afd_credential::provider::Providers::new(database.clone(), Arc::clone(key), Entropy::new());
    let entry = match providers
        .add_entry(
            &tenant,
            &model_name,
            afd_credential::provider::KeyRef {
                workspace_id: &workspace,
                name: "openai",
            },
            now,
        )
        .await
        .expect("add BYOK model entry")
    {
        afd_credential::provider::Added::Stored(entry) => Some(entry),
        _ => None,
    }
    .expect("expected BYOK entry created");

    let mut conn = database.acquire().await.expect("seed turn connection");
    sqlx::query(
        "UPDATE fleet.fleets SET required_tags = ARRAY[$2::text], tenant_model_id = $3 WHERE id = $1",
    )
    .bind(&fleet)
    .bind(tag)
    .bind(&entry.id)
    .execute(&mut *conn)
    .await
    .expect("set tags and tenant model");
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, actor, kind, status, request_json, \
          created_at, updated_at) \
         VALUES ($1, $2, $2, $3, 'steer:api', 'chat', $4, '{\"message\":\"work\"}'::jsonb, $5, $5)",
    )
    .bind(&turn_id)
    .bind(&fleet)
    .bind(&workspace)
    .bind(af_core::turn::status::QUEUED)
    .bind(now.to_sqlx())
    .execute(&mut *conn)
    .await
    .expect("seed active turn");
    sqlx::query("UPDATE loops.threads SET ready_at = $2 WHERE id = $1")
        .bind(&fleet)
        .bind(now.to_sqlx())
        .execute(&mut *conn)
        .await
        .expect("mark thread ready");
    fleet
}

async fn register_active_runner(database: &afd_db::Db, tag: &str) -> afd_runner::Enrolled {
    let runners = Runners::new(database.clone(), Entropy::new());
    let enrolled = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("undelivered-{}.test", mint_id())),
                labels: vec![Cow::Borrowed(tag)],
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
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
    runners
        .heartbeat(
            &enrolled.runner_id,
            &af_wire::runner::HeartbeatRequest {
                capability_report: Some(af_wire::runner::CapabilityReport {
                    durable_tasks_v1: false,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            clock::now(),
        )
        .await
        .expect("activate runner");
    enrolled
}

async fn open_connection(gateway: &Gateway, enrolled: &afd_runner::Enrolled) -> RunnerConnection {
    RunnerConnection::open(
        gateway,
        enrolled.runner_id.clone(),
        enrolled.token.digest().clone(),
        1,
    )
    .await
    .expect("open runner connection")
}

#[path = "test_integration_assign_undelivered/opening.rs"]
mod opening;

#[tokio::test]
async fn test_integration_undelivered_assignment_releases_run_back_to_queue() {
    let (lane, database) = isolated_database().await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let mut cleanup = OwnedRows::new(&lane);
    let key = Arc::new(Kek::from_bytes([0x34; 32]));
    let tag = format!("undelivered-{}", mint_id());
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let fleet = seed_ready_fleet(&database, &key, &mut cleanup, &tag).await;
    let enrolled = register_active_runner(&database, &tag).await;
    opening::check_reused_connection(&database, &bus, &enrolled).await;
    let gateway = build_gateway(database.clone(), bus, &key);
    let mut conn1 = open_connection(&gateway, &enrolled).await;
    let metrics = af_observability::test_util::Capture::install();
    let (turn, fence) = fail_encoder(&conn1, &database, &fleet).await;
    let capture = Capture::install();
    fail_writer(&mut conn1).await;
    let released = capture.only("run_frame_undelivered_released");
    assert_eq!(released.field("released"), Some("true"));
    drop(capture);
    let runner_label = [("runner_id", enrolled.runner_id.as_str())];
    assert_eq!(
        metrics.gauge("agentsfleet_runner_active_runs", &runner_label),
        Some(0)
    );

    let mut conn2 = open_connection(&gateway, &enrolled).await;
    assert!(conn2.assign().await.expect("assign").is_some());
    assert_eq!(
        metrics.gauge("agentsfleet_runner_active_runs", &runner_label),
        Some(1)
    );
    let (again, next): (Uuid7, i64) =
        sqlx::query_as("SELECT turn_id, fencing_token FROM loops.runs WHERE fleet_id = $1")
            .bind(&fleet)
            .fetch_one(&mut *database.acquire().await.expect("pool"))
            .await
            .expect("retry");
    assert_eq!(again, turn);
    assert!(next > fence);
    opening::check_empty_pass(&mut conn2, &database, &turn, next).await;
    conn2.close().await;
    cleanup.finish().await.expect("cleanup rows");
    lane.cleanup().await;
}

// Value: protects=render errors do not charge or consume a retry;
// fails_when=the gateway drops the attempt when its encoder fails;
// seam=the live issue path with an injected encoding error and real ledger.
async fn fail_encoder(
    conn: &RunnerConnection,
    database: &afd_db::Db,
    fleet: &Uuid7,
) -> (Uuid7, i64) {
    let failed = conn
        .fail_assignment_encoding()
        .await
        .expect_err("encoding failure");
    assert_eq!(failed.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(failed.reason(), "closed");
    let (turn, fence, free, billed): (Uuid7, i64, bool, bool) = sqlx::query_as(
        "SELECT a.id, s.fencing_token,
                s.active_run_id IS NULL AND s.ready_at IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM loops.runs WHERE fleet_id = $1),
                EXISTS (SELECT 1 FROM billing.usage_events WHERE fleet_id = $1)
         FROM loops.threads s JOIN loops.active_turns a ON a.thread_id = s.id
         WHERE s.id = $1",
    )
    .bind(fleet)
    .fetch_one(&mut *database.acquire().await.expect("pool"))
    .await
    .expect("read released turn");
    assert!(free);
    assert!(!billed);
    (turn, fence)
}

async fn fail_writer(conn1: &mut RunnerConnection) {
    let err = conn1
        .assign_without_writers()
        .await
        .expect_err("stopped writers cannot deliver");
    assert_eq!(err.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(err.reason(), "closed");
}

async fn isolated_database() -> (TestDatabase, afd_db::Db) {
    // A runner takes any work its labels allow, and a fleet with no required
    // tag allows every runner, so on the shared database this one could be
    // handed another test's.
    let lane = TestDatabase::create().await;
    let migrator = lane.open(DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&migrator)
        .await
        .expect("a schema of its own");
    migrator.close().await;
    let database = lane.open(DbRole::Api, &[]).await;
    (lane, database)
}
