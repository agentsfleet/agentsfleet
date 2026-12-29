//! Unit tests for `DaemonTimerHandler`, run-only expiry pre-probe decisions, and boot retry paths.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::{clock, error_code, test_util::trace::Capture};
use af_crypto::{entropy::Entropy, secret::Kek};
use afd_bus::wake::Wake;
use afd_credential::credential::{Broker, Vendors, platform::Platform};
use afd_cron::{ClaimedTimer, TimerHandler as _, TimerOutcome, TimerType, TurnTimerHandler};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskDependencies, DurableTasks};
use afd_fleet::run::{RunService, Runs};
use afd_gateway::{FrameCeilings, Gateway, GatewayDependencies, RecoverySettings};
use afd_runner::{ExpirySnapshot, Runners};
use afd_turns::Turns;

use super::expiry::RunProbe;
use super::{DaemonTimerHandler, SYSTEM_RETRY_BACKOFF, arm_or_retry_at_boot, next_system_outcome};

pub(super) fn offline_run_service(database: &afd_db::Db, runs: &Runs) -> RunService {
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
            Arc::new(Vendors::new(database.clone(), Platform::empty(), vendors)),
        )),
        restrictions: afd_approval::AccessRestrictions::new(database.clone(), Entropy::new()),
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
    let runners = Runners::new(database.clone(), Entropy::new());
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
    let capture = Capture::install();
    let handler = offline_handler();
    for kind in [
        TimerType::ExpiryReaper,
        TimerType::HeadRefreshRetry,
        TimerType::WaitRecheck,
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
    let events = capture.events();
    for expected in [
        "timer_run_next_expiry_failed",
        "timer_connection_expiry_reaper_failed",
        "timer_expiry_reaper_failed",
    ] {
        assert!(events.iter().any(|ev| ev.field("event") == Some(expected)));
    }
    let mut long_retried = system_timer(TimerType::HeadRefreshRetry);
    long_retried.fired_count = 1_000;
    let before = clock::now();
    let outcome = handler
        .handle_system(&long_retried)
        .await
        .expect("a recheck that failed a thousand times is tried again");
    let wait = match outcome {
        TimerOutcome::RescheduleAt(at) => Some(clock::elapsed(before, at).as_secs()),
        _stopped => None,
    };
    assert!(wait.is_some_and(|seconds| (60..=61).contains(&seconds)));
    for kind in [TimerType::OneShot, TimerType::Cron] {
        assert_eq!(
            handler
                .handle_system(&system_timer(kind))
                .await
                .expect("system handler logs and recovers"),
            TimerOutcome::Fired
        );
    }
}

#[test]
fn next_system_outcome_honors_error_backoff_and_rearm_floor() {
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
fn run_probe_healthy_and_empty_skip_reap() {
    let checked = clock::now();
    let soon = clock::after(checked, Duration::from_secs(15));

    let healthy = ExpirySnapshot {
        earliest: Some(soon),
        checked_at: checked,
    };
    assert_eq!(
        RunProbe::from_result(Ok(&healthy)),
        RunProbe::SkipReap(Some(soon))
    );

    let empty = ExpirySnapshot {
        earliest: None,
        checked_at: checked,
    };
    assert_eq!(RunProbe::from_result(Ok(&empty)), RunProbe::SkipReap(None));
}

#[test]
fn run_probe_inclusive_boundary_and_overdue_trigger_reap() {
    let checked = clock::now();
    let past = clock::before(checked, Duration::from_secs(1));

    // Exact equality (`earliest == checked_at`) must trigger reaping so closed-connection
    // runs (whose SQL probe returns `statement_timestamp()`) are never missed.
    let at_boundary = ExpirySnapshot {
        earliest: Some(checked),
        checked_at: checked,
    };
    assert_eq!(
        RunProbe::from_result(Ok(&at_boundary)),
        RunProbe::Reap {
            probe_failed: false
        }
    );

    let overdue = ExpirySnapshot {
        earliest: Some(past),
        checked_at: checked,
    };
    assert_eq!(
        RunProbe::from_result(Ok(&overdue)),
        RunProbe::Reap {
            probe_failed: false
        }
    );
}

#[tokio::test]
async fn run_probe_error_logs_and_triggers_reap() {
    let capture = Capture::install();
    let offline_runs = Runs::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let err = offline_runs
        .next_reap_expiry()
        .await
        .expect_err("unreachable db");
    assert_eq!(
        RunProbe::from_result(Err(&err)),
        RunProbe::Reap { probe_failed: true }
    );
    let logged = capture.only("timer_run_next_expiry_failed");
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INTERNAL_DB_UNAVAILABLE.as_str())
    );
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
    let target = clock::after(clock::now(), SYSTEM_RETRY_BACKOFF);
    arm_or_retry_at_boot(
        &mut supervisor,
        &store,
        TimerType::ExpiryReaper,
        target,
        "cron:timers:boot-expiry-reaper",
    )
    .await;

    // Poll the spawned retry task so it registers its sleep before advancing paused time.
    tokio::task::yield_now().await;
    tokio::time::advance(SYSTEM_RETRY_BACKOFF).await;
    for _ in 0..64 {
        if capture
            .events()
            .iter()
            .any(|ev| ev.field("event") == Some("timer_boot_arm_retry_failed"))
        {
            break;
        }
        tokio::time::advance(Duration::from_millis(20)).await;
        tokio::task::yield_now().await;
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
