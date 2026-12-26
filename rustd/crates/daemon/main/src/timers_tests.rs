//! Unit and live-database tests for `DaemonTimerHandler` and boot timer retry paths.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;

use af_core::{clock, test_util::trace::Capture};
use af_crypto::{entropy::Entropy, secret::Kek};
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
    let _capture = Capture::install();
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
    assert!(
        wait.is_some_and(|seconds| (60..=61).contains(&seconds)),
        "the wait stays at a minute: {wait:?}"
    );
    for kind in [TimerType::OneShot, TimerType::Cron] {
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
        tokio::time::advance(std::time::Duration::from_millis(20)).await;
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

mod test_integration_timers {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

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

    async fn migrate_private(handle: &afd_db::test_util::TestDatabase) {
        let migrator = handle.open(afd_db::DbRole::Migrator, &[]).await;
        afd_db::Migrator::new()
            .run(&migrator)
            .await
            .expect("migrate private db");
        migrator.close().await;
    }

    #[tokio::test]
    async fn earliest_connection_expiry_fails_when_runs_probe_fails() {
        let database = afd_db::test_util::TestDatabase::shared()
            .open(afd_db::DbRole::Api, &[])
            .await;
        let capture = Capture::install();
        let healthy_runners = Runners::new(database.clone(), Entropy::new());
        let offline_runs = Runs::new(
            afd_db::test_util::unreachable_db(),
            afd_bus::test_util::unreachable(),
            Entropy::new(),
        );
        let probe = super::super::earliest_connection_expiry(&healthy_runners, &offline_runs).await;
        database.close().await;
        assert_eq!(probe, super::super::ExpiryProbe::Failed);
        let logged = capture.only("timer_run_next_expiry_failed");
        assert_eq!(
            logged.field("error_code"),
            Some(af_core::error_code::INTERNAL_DB_UNAVAILABLE.as_str())
        );
    }

    #[tokio::test]
    async fn boot_arm_retry_recovers_after_schema_becomes_ready() {
        let handle = afd_db::test_util::TestDatabase::create().await;
        let database = handle.open(afd_db::DbRole::Api, &[]).await;
        let capture = Capture::install();
        let store = afd_cron::TimerStore::new(
            database.clone(),
            afd_bus::test_util::unreachable(),
            Entropy::new(),
        );
        let mut supervisor = crate::supervisor::Supervisor::new();
        super::super::arm_or_retry_at_boot(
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
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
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
}
