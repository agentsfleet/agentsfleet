//! Live-database integration tests for boot arming and expiry probe failure handling.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::{clock, error_code, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, Isolation, Kvm, NetworkPolicy,
    RegisterRequest, SandboxEngine, SandboxTier,
};
use afd_bus::wake::Wake;
use afd_cron::{ClaimedTimer, TimerOutcome, TimerType, TurnTimerHandler};
use afd_db::DbRole;
use afd_fleet::durable_task::{DurableTaskDependencies, DurableTasks};
use afd_fleet::run::Runs;
use afd_gateway::{FrameCeilings, Gateway, GatewayDependencies, RecoverySettings};
use afd_runner::{Runners, capacity::authority::Decision};
use afd_turns::Turns;

use super::expiry::{ExpiryProbe, earliest_connection_expiry};
use super::tests::offline_run_service;
use super::{DaemonTimerHandler, arm_or_retry_at_boot};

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
) -> (
    af_core::id::Uuid7,
    afd_runner::capacity::authority::Confirmed,
) {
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

async fn migrate_private(handle: &afd_db::test_util::TestDatabase) {
    let migrator = handle.open(DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&migrator)
        .await
        .expect("migrate private db");
    migrator.close().await;
}

#[tokio::test]
async fn earliest_connection_expiry_fails_when_runs_probe_fails() {
    let database = afd_db::test_util::TestDatabase::shared()
        .open(DbRole::Api, &[])
        .await;
    let capture = Capture::install();
    let healthy_runners = Runners::new(database.clone(), Entropy::new());
    let offline_runs = Runs::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let probe = earliest_connection_expiry(&healthy_runners, &offline_runs).await;
    database.close().await;
    assert_eq!(probe, ExpiryProbe::Failed);
    let logged = capture.only("timer_run_next_expiry_failed");
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INTERNAL_DB_UNAVAILABLE.as_str())
    );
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
