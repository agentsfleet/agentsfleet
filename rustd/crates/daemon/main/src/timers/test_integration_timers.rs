//! Live-database integration tests for run-only boot arming and expiry probe failure handling.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::{clock, error_code, id::Uuid7, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, Isolation, Kvm, NetworkPolicy,
    RegisterRequest, SandboxEngine, SandboxTier,
};
use af_wire::turn::TurnKind;
use afd_bus::wake::Wake;
use afd_cron::{ClaimedTimer, TimerOutcome, TimerType, TurnTimerHandler};
use afd_db::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, WorkspaceSeed, mint_id};
use afd_fleet::durable_task::{DurableTaskDependencies, DurableTasks};
use afd_fleet::run::{Billed, Runs};
use afd_gateway::{FrameCeilings, Gateway, GatewayDependencies, RecoverySettings};
use afd_runner::{Runners, capacity::authority::Authority, capacity::authority::Decision};
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use super::expiry::{ExpiryProbe, earliest_run_expiry};
use super::tests::offline_run_service;
use super::{DaemonTimerHandler, arm_initial_expiry_reaper, arm_or_retry_at_boot};

#[derive(Debug, Default)]
struct CountingSystemHandler(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl afd_cron::TimerHandler for CountingSystemHandler {
    async fn handle_one_shot(&self, _: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        Ok(TimerOutcome::Fired)
    }
    async fn handle_cron(&self, _: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        Ok(TimerOutcome::Fired)
    }
    async fn handle_system(&self, timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        if timer.timer_type == TimerType::ExpiryReaper {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        Ok(TimerOutcome::Fired)
    }
}

pub(super) fn handler_with(
    database: afd_db::Db,
    bus: afd_bus::Handle,
    runners: Runners,
    runs: Runs,
) -> DaemonTimerHandler {
    let run_service = offline_run_service(&database, &runs);
    let turns = Turns::new(database.clone(), bus.clone(), Entropy::new());
    let client = afd_identity::direct(af_core::timing::STREAM_ANSWER_TIMEOUT)
        .build()
        .expect("github client");
    let deps = DurableTaskDependencies {
        github: Some(afd_fleet::durable_task::Github::new(
            run_service.clone(),
            client,
        )),
        ..DurableTaskDependencies::from(&run_service)
    };
    let durable_tasks = DurableTasks::new(runs.clone(), turns.clone(), deps);
    let gateway = Gateway::new(GatewayDependencies {
        recovery: RecoverySettings::default(),
        runners: runners.clone(),
        database,
        runs: run_service,
        bus: bus.clone(),
        stream_limit: afd_sse::StreamLimit::new(usize::MAX),
        wake: Wake::default(),
        frame_memory: af_stream::MemoryLimits::default(),
        wall_clock: Arc::new(clock::SystemClock),
        analytics: af_observability::Analytics::silent(),
        frames: FrameCeilings::default(),
    });
    DaemonTimerHandler {
        turns: TurnTimerHandler::new(turns),
        runners,
        runs,
        durable_tasks,
        gateway,
        bus,
    }
}

async fn register_active_runner(
    runners: &Runners,
    host_id: &str,
    now: jiff::Timestamp,
) -> afd_runner::Enrolled {
    let enrolled = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Borrowed(host_id),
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
    runners
        .heartbeat(
            &enrolled.runner_id,
            &HeartbeatRequest {
                capability_report: Some(CapabilityReport {
                    durable_tasks_v1: false,
                    build_id: None,
                    engine: SandboxEngine::Firecracker,
                    isolation: Isolation::HardwareVm,
                    kvm: Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            now,
        )
        .await
        .expect("heartbeat runner");
    enrolled
}

pub(super) async fn open_healthy_connection(
    runners: &Runners,
    host_id: &str,
) -> (Uuid7, afd_runner::capacity::authority::Confirmed) {
    let now = clock::now();
    let enrolled = register_active_runner(runners, host_id, now).await;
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
    (enrolled.runner_id, confirmed)
}

pub(super) async fn issue_active_run_on_connection(
    api_db: &afd_db::Db,
    bus: &afd_bus::Handle,
    runner_id: &Uuid7,
    authority: Authority,
    fleet_name: &str,
) -> (Uuid7, Uuid7) {
    let now = clock::now();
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
    .name(fleet_name)
    .tags(&[])
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("seed fleet");
    drop(conn);

    let turns = Turns::new(api_db.clone(), bus.clone(), Entropy::new());
    turns
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Unrepeatable,
            fleet: &fleet,
            workspace: &workspace,
            actor: "fixture:user",
            event_type: TurnKind::Chat,
            request_json: r#"{"message":"ping"}"#,
            reply: Reply::None,
            sender_id: None,
        })
        .await
        .expect("admit turn");
    let runs = Runs::new(api_db.clone(), bus.clone(), Entropy::new()).for_connection(authority);
    let acquired = runs
        .select(runner_id, &[])
        .await
        .expect("assign turn to connection")
        .expect("queued turn must be assigned");
    assert_eq!(acquired.fleet_id, fleet);
    let issued = runs
        .issue(
            runner_id,
            &acquired,
            Billed {
                tenant_id: &tenant,
                posture: "platform",
                provider: "openai",
                model: "gpt-4o-mini",
            },
            clock::now(),
        )
        .await
        .expect("issue query")
        .expect("run issued on healthy connection");
    (fleet, issued.run_id)
}

async fn migrate_private(handle: &afd_db::test_util::TestDatabase) {
    let migrator = handle.open(DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&migrator)
        .await
        .expect("migrate private db");
    migrator.close().await;
}

#[tokio::test]
async fn earliest_run_expiry_and_boot_arm_are_run_only() {
    let handle = afd_db::test_util::TestDatabase::create().await;
    migrate_private(&handle).await;
    let database = handle.open(DbRole::Api, &[]).await;
    let bus = afd_bus::test_util::unreachable();
    let runners = Runners::new(database.clone(), Entropy::new());
    let runs = Runs::new(database.clone(), bus.clone(), Entropy::new());
    let store = afd_cron::TimerStore::new(database.clone(), bus.clone(), Entropy::new());

    // Open healthy runner connection with 0 active runs: probe returns None and boot arms 0 timers.
    let (runner_id, confirmed) = open_healthy_connection(&runners, "boot-idle-host").await;
    assert_eq!(earliest_run_expiry(&runs).await, ExpiryProbe::Next(None));
    let mut supervisor = crate::supervisor::Supervisor::new();
    arm_initial_expiry_reaper(&mut supervisor, &store, &runs).await;
    assert_eq!(
        afd_cron::timer::claim::next_due_delay(&database)
            .await
            .expect("next_due_delay"),
        None,
        "idle connected runner must arm 0 ExpiryReaper timers at boot"
    );

    // Issuing an active run makes boot probe return the connection heartbeat expiry and arm 1 timer.
    let (_fleet, _run_id) = issue_active_run_on_connection(
        &database,
        &bus,
        &runner_id,
        confirmed.authority,
        "boot-active-fleet",
    )
    .await;
    assert_eq!(
        earliest_run_expiry(&runs).await,
        ExpiryProbe::Next(Some(confirmed.heartbeat_expires_at))
    );
    arm_initial_expiry_reaper(&mut supervisor, &store, &runs).await;
    let armed_delay = afd_cron::timer::claim::next_due_delay(&database)
        .await
        .expect("next_due_delay after active boot arm")
        .expect("active run must arm ExpiryReaper at boot");
    let expected_delay = clock::elapsed(clock::now(), confirmed.heartbeat_expires_at);
    assert!(
        armed_delay.abs_diff(expected_delay) < Duration::from_secs(2),
        "expected armed delay near {expected_delay:?}, got {armed_delay:?}"
    );

    // Probe failure logs `timer_run_next_expiry_failed` and arms retry backoff.
    let capture = Capture::install();
    let offline_runs = Runs::new(afd_db::test_util::unreachable_db(), bus, Entropy::new());
    assert_eq!(
        earliest_run_expiry(&offline_runs).await,
        ExpiryProbe::Failed
    );
    let logged = capture.only("timer_run_next_expiry_failed");
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INTERNAL_DB_UNAVAILABLE.as_str())
    );
    arm_initial_expiry_reaper(&mut supervisor, &store, &offline_runs).await;

    let report = supervisor.shutdown().await;
    database.close().await;
    handle.cleanup().await;
    assert!(report.is_clean(), "expected clean shutdown, got {report:?}");
}

#[tokio::test]
async fn boot_arm_retry_recovers_after_schema_becomes_ready() {
    let handle = afd_db::test_util::TestDatabase::create().await;
    let database = handle.open(DbRole::Api, &[]).await;
    let capture = Capture::install();
    let store = afd_cron::TimerStore::new(
        database.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let mut supervisor = crate::supervisor::Supervisor::new();
    arm_or_retry_at_boot(
        &mut supervisor,
        &store,
        TimerType::ExpiryReaper,
        clock::now(),
        "cron:timers:boot-expiry-reaper",
    )
    .await;
    migrate_private(&handle).await;
    for _ in 0..300 {
        if capture
            .events()
            .iter()
            .any(|ev| ev.field("event") == Some("timer_boot_arm_recovered"))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let report = supervisor.shutdown().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let claimed = afd_cron::TimerDispatcher::new(
        database.clone(),
        Arc::new(CountingSystemHandler(Arc::clone(&seen))),
    )
    .claim_and_dispatch_once()
    .await;
    database.close().await;
    handle.cleanup().await;

    assert!(report.is_clean(), "expected clean shutdown, got {report:?}");
    assert_eq!(claimed.expect("claim armed expiry_reaper timer"), 1);
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    let recovered = capture.only("timer_boot_arm_recovered");
    assert_eq!(recovered.field("timer_type"), Some("expiry_reaper"));
    assert!(recovered.field("attempt").is_some());
}
