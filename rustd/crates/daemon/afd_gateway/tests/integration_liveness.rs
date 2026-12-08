//! Dimension 4.1 — `MIN(run_expires_at)`, reconnect supersede, replica drain, and
//! `record_silence` wake never strand runs or parked chats (`M266_001` §4).
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use af_core::{
    clock::{self, FixedClock},
    id::Uuid7,
};
use af_crypto::{entropy::Entropy, secret::Kek};
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, NetworkPolicy, RegisterRequest, SandboxTier,
};
use afd_bus::{Subject, wake::Wake};
use afd_credential::credential::{Broker, Vendors, platform::Platform};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::run::{AssignedRun, RunService, Runs};
use afd_gateway::{
    FrameCeilings, Gateway, GatewayDependencies, RecoverySettings,
    test_util::{depart_with_runs, earliest_outstanding_run_expiry, run_silence_visit},
};
use afd_runner::Runners;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

fn build_gateway(
    database: afd_db::Db,
    bus: afd_bus::Handle,
    wake: Wake,
    wall_clock: Arc<dyn clock::Clock>,
) -> Gateway {
    let key = Arc::new(Kek::from_bytes([0x22; 32]));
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
            Arc::new(Vendors::new(Platform::empty(), vendors)),
        )),
        grants: afd_approval::IntegrationGrants::new(database.clone(), Entropy::new()),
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
        wall_clock,
        analytics: af_observability::Analytics::silent(),
        frames: FrameCeilings::default(),
    })
}

async fn seed_active_run(
    database: &afd_db::Db,
    run_id: &Uuid7,
    runner_id: &Uuid7,
    fleet_id: &Uuid7,
    workspace_id: &Uuid7,
    tenant_id: &Uuid7,
    turn_id: &Uuid7,
    fence: i64,
    started_at: Timestamp,
    expires_at: Timestamp,
) {
    let mut conn = database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO thread.runs \
         (id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
          posture, provider, model, last_metered_at, fencing_token, run_expires_at, \
          status, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'platform', 'anthropic', 'claude-sonnet-4-6', \
                 $7, $8, $9, 'active', $7, $7)",
    )
    .bind(run_id)
    .bind(runner_id)
    .bind(fleet_id)
    .bind(workspace_id)
    .bind(tenant_id)
    .bind(turn_id)
    .bind(started_at.to_sqlx())
    .bind(fence)
    .bind(expires_at.to_sqlx())
    .execute(&mut *conn)
    .await
    .expect("seed active run");
}

#[tokio::test]
async fn integration_liveness_min_expiry_supersede_drain_and_silence_wake() {
    // Dedicated database so table-wide `MIN(run_expires_at)` and cluster `lease_reaper`
    // timer assertions are completely isolated from parallel tests.
    let lane = TestDatabase::create().await;
    let migrator = lane.open(DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&migrator)
        .await
        .expect("migrate isolated database");
    migrator.close().await;
    let database = lane.open(DbRole::Api, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let now = clock::now();

    let tenant = mint_id();
    let workspace = mint_id();
    let fleet_early = mint_id();
    let fleet_late = mint_id();
    let parked_fleet = mint_id();
    {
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
        for (fid, name) in [
            (&fleet_early, "early-liveness-fleet"),
            (&fleet_late, "late-liveness-fleet"),
            (&parked_fleet, "parked-chat-fleet"),
        ] {
            FleetSeed::new(fid, &workspace, &tenant, afd_state::FleetStatus::Active.as_str())
                .name(name)
                .at(now)
                .insert(&mut *conn)
                .await
                .expect("fleet");
        }
    }

    let runners = Runners::new(database.clone(), Entropy::new());
    let registered = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Borrowed("liveness-host-1"),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 2,
                },
                labels: Vec::new(),
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register runner");

    // 1. Seed +3s and +38s active runs and verify `select_outstanding_run_expiry.sql` returns
    // `MIN(run_expires_at)` (+3s), NOT `MAX` (+38s).
    let run_early = mint_id();
    let run_late = mint_id();
    let exp_early = clock::after(now, Duration::from_secs(3));
    let exp_late = clock::after(now, Duration::from_secs(38));
    seed_active_run(
        &database,
        &run_early,
        &registered.runner_id,
        &fleet_early,
        &workspace,
        &tenant,
        &mint_id(),
        1,
        now,
        exp_early,
    )
    .await;
    seed_active_run(
        &database,
        &run_late,
        &registered.runner_id,
        &fleet_late,
        &workspace,
        &tenant,
        &mint_id(),
        1,
        now,
        exp_late,
    )
    .await;

    let earliest = earliest_outstanding_run_expiry(&database)
        .await
        .expect("boot expiry query")
        .expect("at least one active run");
    let delta_to_early = earliest.duration_since(exp_early).abs();
    assert!(
        delta_to_early < jiff::SignedDuration::from_millis(50),
        "expected MIN(run_expires_at) (~+3s), got {earliest} (early={exp_early}, late={exp_late})"
    );

    // 2. Supersede departure with runs (+3s and +38s) must keep `lease_reaper` armed at +3s.
    let wake = Wake::default();
    let gateway = build_gateway(
        database.clone(),
        bus.clone(),
        wake.clone(),
        Arc::new(FixedClock::at(now)),
    );
    depart_with_runs(
        &gateway,
        registered.runner_id.clone(),
        mint_id(),
        vec![
            AssignedRun {
                run_id: run_early.clone(),
                expires_at: exp_early,
                target: None,
                reported: None,
            },
            AssignedRun {
                run_id: run_late.clone(),
                expires_at: exp_late,
                target: None,
                reported: None,
            },
        ],
        true,
        false,
    )
    .expect("superseded depart");

    // Allow the spawned departure task to persist the durable `lease_reaper` timer.
    let mut armed_fire_at: Option<Timestamp> = None;
    for _ in 0..40 {
        let mut conn = database.acquire().await.expect("conn");
        let row: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(
            "SELECT fire_at FROM thread.timers \
             WHERE workspace_id IS NULL AND timer_type = 'lease_reaper' \
               AND cancelled_at IS NULL AND fired_at IS NULL",
        )
        .fetch_optional(&mut *conn)
        .await
        .expect("read lease_reaper timer");
        if let Some(ts) = row {
            armed_fire_at = Some(ts.to_jiff());
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let supersede_fire = armed_fire_at.expect("supersede must arm durable lease_reaper timer");
    assert!(
        supersede_fire.duration_since(exp_early).abs() < jiff::SignedDuration::from_millis(50),
        "lease_reaper armed at earliest (+3s) expiry, not +38s"
    );

    // 3. Replica drain hands off live runs via durable `lease_reaper` without losing the timer.
    {
        let mut conn = database.acquire().await.expect("conn");
        sqlx::query("DELETE FROM thread.timers WHERE timer_type = 'lease_reaper'")
            .execute(&mut *conn)
            .await
            .expect("reset lease_reaper for drain check");
    }
    let drain_gateway = build_gateway(
        database.clone(),
        bus.clone(),
        Wake::default(),
        Arc::new(FixedClock::at(now)),
    );
    depart_with_runs(
        &drain_gateway,
        registered.runner_id.clone(),
        mint_id(),
        vec![AssignedRun {
            run_id: run_early.clone(),
            expires_at: exp_early,
            target: None,
            reported: None,
        }],
        false,
        true,
    )
    .expect("drain depart");
    drain_gateway
        .drain(tokio::time::Instant::now() + Duration::from_secs(5))
        .await
        .expect("drain completes");
    let drain_fire: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "SELECT fire_at FROM thread.timers \
         WHERE workspace_id IS NULL AND timer_type = 'lease_reaper' \
           AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .fetch_one(&mut *database.acquire().await.expect("conn"))
    .await
    .expect("draining replica must leave durable lease_reaper timer behind");
    assert!(
        drain_fire.to_jiff().duration_since(exp_early).abs()
            < jiff::SignedDuration::from_millis(50)
    );

    // 4. Advance `run_early` past its deadline (+3s) while `run_late` (+38s) stays live, and
    // run the `lease_reaper` handler (`Runs::reap_expired_runs`).
    {
        let mut conn = database.acquire().await.expect("conn");
        sqlx::query(
            "UPDATE thread.runs \
             SET created_at = now() - interval '5 seconds', \
                 last_metered_at = now() - interval '5 seconds', \
                 run_expires_at = now() - interval '1 second' \
             WHERE id = $1",
        )
        .bind(&run_early)
        .execute(&mut *conn)
        .await
        .expect("expire early run");
    }
    let runs_store = Runs::new(database.clone(), bus.clone(), Entropy::new());
    let reaped = runs_store
        .reap_expired_runs(clock::now())
        .await
        .expect("reap expired runs");
    assert_eq!(reaped, vec![fleet_early.clone()]);
    {
        let mut conn = database.acquire().await.expect("conn");
        let (early_status, early_billed): (String, bool) = sqlx::query_as(
            "SELECT status, billed_at IS NOT NULL FROM thread.runs WHERE id = $1",
        )
        .bind(&run_early)
        .fetch_one(&mut *conn)
        .await
        .expect("early run row");
        let late_status: String =
            sqlx::query_scalar("SELECT status FROM thread.runs WHERE id = $1")
                .bind(&run_late)
                .fetch_one(&mut *conn)
                .await
                .expect("late run row");
        assert_eq!(early_status, "expired");
        assert!(early_billed, "reaped run must have billed_at stamped");
        assert_eq!(late_status, "active", "unexpired +38s run remains active");
    }

    // 5. Silence visit on a runner holding a parked chat thread (10m park window) publishes
    // `Subject::ThreadWake(parked_fleet)` and calls `wake.recheck()` immediately.
    let beat_at = clock::before(now, runners.offline_after() + Duration::from_secs(5));
    runners
        .heartbeat(
            &registered.runner_id,
            &HeartbeatRequest {
                capability_report: Some(CapabilityReport {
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
            beat_at,
        )
        .await
        .expect("seed runner beat");
    {
        let mut conn = database.acquire().await.expect("conn");
        sqlx::query("UPDATE runner.runners SET last_seen_at = $2 WHERE id = $1")
            .bind(&registered.runner_id)
            .bind(beat_at.to_sqlx())
            .execute(&mut *conn)
            .await
            .expect("backdate last_seen_at");
        sqlx::query(
            "INSERT INTO thread.threads \
             (id, fleet_id, last_runner_id, fencing_token, run_expires_at, park_expires_at, \
              created_at, updated_at) \
             VALUES ($1, $1, $2, 1, now() - interval '10 seconds', now() + interval '10 minutes', \
                     now(), now()) \
             ON CONFLICT (id) DO UPDATE \
             SET last_runner_id = EXCLUDED.last_runner_id, \
                 run_expires_at = EXCLUDED.run_expires_at, \
                 park_expires_at = EXCLUDED.park_expires_at",
        )
        .bind(&parked_fleet)
        .bind(&registered.runner_id)
        .execute(&mut *conn)
        .await
        .expect("seed 10m parked chat thread");
    }

    let mut parked_wake_sub = bus
        .subscribe(&Subject::ThreadWake(parked_fleet.clone()))
        .await
        .expect("subscribe ThreadWake");
    let silence_wake = Wake::default();
    let mut gens = silence_wake.generations();
    gens.borrow_and_update();
    let silence_gateway = build_gateway(
        database.clone(),
        bus.clone(),
        silence_wake.clone(),
        Arc::new(FixedClock::at(now)),
    );

    run_silence_visit(&silence_gateway, &registered.runner_id)
        .await
        .expect("silence visit succeeds immediately");
    tokio::time::timeout(Duration::from_secs(2), parked_wake_sub.recv())
        .await
        .expect("parked chat wakes immediately on Subject::ThreadWake without waiting 10m")
        .expect("ThreadWake message");
    assert!(
        gens.has_changed().expect("watch recv"),
        "silence visit also triggers local wake.recheck()"
    );
    assert!(silence_wake.recovery().is_some());

    gateway
        .drain(tokio::time::Instant::now() + Duration::from_secs(2))
        .await
        .expect("gateway drain");
    silence_gateway
        .drain(tokio::time::Instant::now() + Duration::from_secs(2))
        .await
        .expect("silence gateway drain");
    database.close().await;
    lane.cleanup().await;
}
