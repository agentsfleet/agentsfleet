//! Unit tests for `DaemonTimerHandler`, expiry pre-probe decisions, and boot retry paths.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::{clock, test_util::trace::Capture};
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

use super::expiry::{
    ExpiryProbe, ExpiryWindow, PreProbeDecision, SideProbe, min_optional_timestamp,
};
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
        "timer_connection_next_expiry_failed",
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
fn min_optional_timestamp_picks_earliest_present_instant() {
    let early = clock::now();
    let late = clock::after(early, Duration::from_secs(60));
    assert_eq!(min_optional_timestamp(Some(early), Some(late)), Some(early));
    assert_eq!(min_optional_timestamp(Some(late), None), Some(late));
    assert_eq!(min_optional_timestamp(None, Some(early)), Some(early));
    assert_eq!(min_optional_timestamp(None, None), None);
}

#[test]
fn expiry_window_healthy_and_empty_take_fast_path() {
    let checked = clock::now();
    let soon = clock::after(checked, Duration::from_secs(15));
    let later = clock::after(checked, Duration::from_secs(45));

    let healthy = ExpiryWindow {
        connections: SideProbe::Ready(ExpirySnapshot {
            earliest: Some(later),
            checked_at: checked,
        }),
        runs: SideProbe::Ready(ExpirySnapshot {
            earliest: Some(soon),
            checked_at: checked,
        }),
    };
    assert_eq!(healthy.decision(), PreProbeDecision::SkipReap(Some(soon)));
    assert!(!healthy.has_failure());
    assert_eq!(healthy.into_probe(), ExpiryProbe::Next(Some(soon)));
    assert!(!healthy.connections.needs_reap());
    assert!(!healthy.runs.needs_reap());

    let empty = ExpiryWindow {
        connections: SideProbe::Ready(ExpirySnapshot {
            earliest: None,
            checked_at: checked,
        }),
        runs: SideProbe::Ready(ExpirySnapshot {
            earliest: None,
            checked_at: checked,
        }),
    };
    assert_eq!(empty.decision(), PreProbeDecision::SkipReap(None));
    assert_eq!(empty.into_probe(), ExpiryProbe::Next(None));
}

#[test]
fn expiry_window_inclusive_boundary_and_overdue_trigger_reap() {
    let checked = clock::now();
    let later = clock::after(checked, Duration::from_secs(45));
    let past = clock::before(checked, Duration::from_secs(1));
    let healthy_side = SideProbe::Ready(ExpirySnapshot {
        earliest: Some(later),
        checked_at: checked,
    });

    // Exact equality (`earliest == checked_at`) must trigger reaping so closed-connection
    // runs (whose SQL probe returns `statement_timestamp()`) are never missed.
    let run_at_boundary = ExpiryWindow {
        connections: healthy_side,
        runs: SideProbe::Ready(ExpirySnapshot {
            earliest: Some(checked),
            checked_at: checked,
        }),
    };
    assert_eq!(run_at_boundary.decision(), PreProbeDecision::Reap);
    assert!(!run_at_boundary.connections.needs_reap() && run_at_boundary.runs.needs_reap());

    let conn_overdue = ExpiryWindow {
        connections: SideProbe::Ready(ExpirySnapshot {
            earliest: Some(past),
            checked_at: checked,
        }),
        runs: SideProbe::Ready(ExpirySnapshot {
            earliest: None,
            checked_at: checked,
        }),
    };
    assert_eq!(conn_overdue.decision(), PreProbeDecision::Reap);
    assert!(conn_overdue.connections.needs_reap() && !conn_overdue.runs.needs_reap());
}

#[test]
fn expiry_window_probe_failures_trigger_reap() {
    let checked = clock::now();
    let healthy_side = SideProbe::Ready(ExpirySnapshot {
        earliest: Some(clock::after(checked, Duration::from_secs(45))),
        checked_at: checked,
    });

    let conn_failed = ExpiryWindow {
        connections: SideProbe::Failed,
        runs: healthy_side,
    };
    assert_eq!(conn_failed.decision(), PreProbeDecision::Reap);
    assert!(conn_failed.has_failure() && conn_failed.connections.needs_reap());
    assert!(!conn_failed.runs.needs_reap());
    assert_eq!(conn_failed.into_probe(), ExpiryProbe::Failed);

    let run_failed = ExpiryWindow {
        connections: healthy_side,
        runs: SideProbe::Failed,
    };
    assert_eq!(run_failed.decision(), PreProbeDecision::Reap);
    assert!(run_failed.has_failure() && run_failed.runs.needs_reap());
    assert!(!run_failed.connections.needs_reap());
    assert_eq!(run_failed.into_probe(), ExpiryProbe::Failed);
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
