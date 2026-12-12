//! Unit tests for `DaemonTimerHandler` error-logging branches across system timers.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;

use af_core::{clock, test_util::trace::Capture};
use af_crypto::{entropy::Entropy, secret::Kek};
use afd_approval::Inbox;
use afd_bus::wake::Wake;
use afd_credential::credential::{Broker, Vendors, platform::Platform};
use afd_cron::{ClaimedTimer, TimerHandler as _, TimerOutcome, TimerType, TurnTimerHandler};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskDependencies, DurableTasks};
use afd_fleet::run::{RunService, Runs};
use afd_gateway::{FrameCeilings, Gateway, GatewayDependencies, RecoverySettings};
use afd_runner::Runners;
use afd_turns::Turns;

use super::DaemonTimerHandler;

fn offline_run_service(database: &afd_db::Db, runs: &Runs) -> RunService {
    let key = Arc::new(Kek::from_bytes([0x44; 32]));
    let vendors = afd_identity::direct(af_core::timing::STREAM_ANSWER_TIMEOUT)
        .build()
        .expect("vendor client");
    let vault = afd_vault::Vault::new(database.clone(), Arc::clone(&key), Entropy::new());
    RunService {
        durable_task_reports: None,
        turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(
            afd_fleet::durable_task::storage::CheckpointKeys::new(
                database.clone(),
                vault.clone(),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
        ),
        runs: runs.clone(),
        accounts: afd_billing::Accounts::new(database.clone()),
        biller: Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone())),
        memories: afd_memory::Memories::new(database.clone(), Entropy::new()),
        providers: afd_credential::provider::Providers::new(database.clone(), key, Entropy::new()),
        vault,
        broker: Arc::new(Broker::new(
            Arc::new(afd_credential::secrets::Registry::default()),
            Arc::new(Vendors::new(Platform::empty(), vendors)),
        )),
        grants: afd_approval::IntegrationGrants::new(database.clone(), Entropy::new()),
        thread: Arc::new(afd_fleet::run::history::Conversations::new(
            database.clone(),
        )),
    }
}

fn offline_handler() -> DaemonTimerHandler {
    let database = afd_db::test_util::unreachable_db();
    let bus = afd_bus::test_util::unreachable();
    let runs = Runs::new(database.clone(), bus.clone(), Entropy::new());
    let run_service = offline_run_service(&database, &runs);
    let turns = Turns::new(database.clone(), bus.clone(), Entropy::new());
    let durable_tasks = DurableTasks::new(
        runs.clone(),
        turns.clone(),
        DurableTaskDependencies::from(&run_service),
    );
    let runners = Runners::new(database.clone(), Entropy::new());
    let gateway = Gateway::new(GatewayDependencies {
        recovery: RecoverySettings::default(),
        runners: runners.clone(),
        database: database.clone(),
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
        turns: TurnTimerHandler::new(turns.clone()),
        runners,
        runs,
        durable_tasks,
        approvals: Inbox::new(database, bus.clone(), turns),
        gateway,
        bus,
    }
}

fn system_timer(timer_type: TimerType) -> ClaimedTimer {
    let now = clock::now();
    ClaimedTimer {
        id: mint_id(),
        workspace_id: Some(mint_id()),
        fleet_id: Some(mint_id()),
        thread_id: Some(mint_id()),
        schedule_id: None,
        durable_task_id: Some(mint_id()),
        timer_type,
        prompt: "sys".to_owned(),
        fire_at: now,
        claimed_at: now,
        exact_timing: true,
        max_iterations: None,
        fired_count: 1,
        daemon: false,
        exhausted: false,
    }
}

#[tokio::test]
async fn daemon_timer_handler_logs_and_survives_unreachable_db_across_system_timers() {
    let _capture = Capture::install();
    let handler = offline_handler();
    for kind in [
        TimerType::ExpiryReaper,
        TimerType::ApprovalSweep,
        TimerType::HeadRefreshRetry,
    ] {
        let outcome = handler
            .handle_system(&system_timer(kind))
            .await
            .expect("system handler logs and reschedules on unreachable db");
        assert!(
            matches!(outcome, TimerOutcome::RescheduleAt(_)),
            "expected RescheduleAt for {kind:?}, got {outcome:?}"
        );
    }
    let mut exhausted_retry = system_timer(TimerType::HeadRefreshRetry);
    exhausted_retry.fired_count = super::HEAD_REFRESH_DB_ERROR_MAX_RETRIES;
    assert_eq!(
        handler
            .handle_system(&exhausted_retry)
            .await
            .expect("exhausted head_refresh_retry stops rescheduling"),
        TimerOutcome::Fired
    );
    for kind in [TimerType::WaitRecheck, TimerType::OneShot, TimerType::Cron] {
        let outcome = handler
            .handle_system(&system_timer(kind))
            .await
            .expect("system handler logs and recovers");
        assert_eq!(outcome, TimerOutcome::Fired);
    }
}

#[test]
fn next_system_outcome_honors_error_backoff_and_rearm_floor() {
    use std::time::Duration;

    use super::{SYSTEM_RETRY_BACKOFF, next_system_outcome};

    let now = clock::now();
    let far = clock::after(now, Duration::from_secs(300));
    let retry_at = clock::after(now, SYSTEM_RETRY_BACKOFF);

    assert_eq!(
        next_system_outcome(now, Some(far), true),
        TimerOutcome::RescheduleAt(retry_at)
    );
    assert_eq!(
        next_system_outcome(now, None, true),
        TimerOutcome::RescheduleAt(retry_at)
    );
    assert_eq!(next_system_outcome(now, None, false), TimerOutcome::Fired);
}

#[test]
fn min_optional_timestamp_picks_earliest_present_instant() {
    use std::time::Duration;

    use super::min_optional_timestamp;

    let early = clock::now();
    let late = clock::after(early, Duration::from_secs(60));
    assert_eq!(min_optional_timestamp(Some(early), Some(late)), Some(early));
    assert_eq!(min_optional_timestamp(Some(late), None), Some(late));
    assert_eq!(min_optional_timestamp(None, Some(early)), Some(early));
    assert_eq!(min_optional_timestamp(None, None), None);
}

#[tokio::test(start_paused = true)]
async fn boot_arm_retry_logs_attempt_and_stops_cleanly_on_shutdown() {
    let capture = Capture::install();
    let store = afd_cron::TimerStore::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let mut supervisor = crate::supervisor::Supervisor::new();
    let target = clock::after(clock::now(), super::SYSTEM_RETRY_BACKOFF);
    super::arm_or_retry_at_boot(
        &mut supervisor,
        &store,
        TimerType::ExpiryReaper,
        target,
        "cron:timers:boot-expiry-reaper",
    )
    .await;

    // Poll the spawned retry task so it registers its sleep before advancing paused time.
    tokio::task::yield_now().await;
    tokio::time::advance(super::SYSTEM_RETRY_BACKOFF).await;
    for _ in 0..64 {
        if capture
            .events()
            .iter()
            .any(|ev| ev.field("event") == Some("timer_boot_arm_retry_failed"))
        {
            break;
        }
        tokio::task::yield_now().await;
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let report = supervisor.shutdown().await;
    assert!(report.is_clean(), "expected clean shutdown, got {report:?}");
    assert_eq!(report.joined, vec!["cron:timers:boot-expiry-reaper"]);

    let events = capture.events();
    let initial = events
        .iter()
        .find(|ev| ev.field("event") == Some("timer_boot_arm_failed"))
        .expect("initial boot arm failure must be logged");
    assert_eq!(initial.field("timer_type"), Some("expiry_reaper"));
    let retry = events
        .iter()
        .find(|ev| ev.field("event") == Some("timer_boot_arm_retry_failed"))
        .expect("retry failure must be logged after SYSTEM_RETRY_BACKOFF");
    assert_eq!(retry.field("timer_type"), Some("expiry_reaper"));
    assert_eq!(retry.field("attempt"), Some("1"));
}

async fn migrate_private(handle: &afd_db::test_util::TestDatabase) {
    let migrator = handle.open(afd_db::DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&migrator)
        .await
        .expect("migrate private db");
    migrator.close().await;
}

#[tokio::test]
async fn integration_earliest_connection_expiry_fails_when_runs_probe_fails() {
    let handle = afd_db::test_util::TestDatabase::create().await;
    migrate_private(&handle).await;
    let database = handle.open(afd_db::DbRole::Api, &[]).await;
    let healthy_runners = Runners::new(database.clone(), Entropy::new());
    let offline_runs = Runs::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    assert_eq!(
        super::earliest_connection_expiry(&healthy_runners, &offline_runs).await,
        super::ExpiryProbe::Failed
    );
    database.close().await;
    handle.cleanup().await;
}

#[tokio::test]
async fn integration_boot_arm_retry_recovers_after_schema_becomes_ready() {
    let capture = Capture::install();
    let handle = afd_db::test_util::TestDatabase::create().await;
    let database = handle.open(afd_db::DbRole::Api, &[]).await;
    let store = afd_cron::TimerStore::new(
        database.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let mut supervisor = crate::supervisor::Supervisor::new();
    let target = clock::after(clock::now(), super::SYSTEM_RETRY_BACKOFF);
    super::arm_or_retry_at_boot(
        &mut supervisor,
        &store,
        TimerType::ApprovalSweep,
        target,
        "cron:timers:boot-approval-sweep",
    )
    .await;
    migrate_private(&handle).await;
    for _ in 0..100 {
        if capture
            .events()
            .iter()
            .any(|ev| ev.field("event") == Some("timer_boot_arm_recovered"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let report = supervisor.shutdown().await;
    assert!(report.is_clean(), "expected clean shutdown, got {report:?}");
    assert!(
        capture
            .events()
            .iter()
            .any(|ev| ev.field("event") == Some("timer_boot_arm_recovered"))
    );
    database.close().await;
    handle.cleanup().await;
}
