//! Live-database `pg_stat_statements` proofs for run-only `ExpiryReaper` pre-probing and sweeps.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::time::Duration;

use af_core::{clock, error_code, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use afd_bus::Subject;
use afd_cron::TimerOutcome;
use afd_db::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_fleet::run::Runs;
use afd_runner::Runners;

use super::test_integration_timers::{
    handler_with, issue_active_run_on_connection, open_healthy_connection,
};
use super::{SYSTEM_REARM_FLOOR, SYSTEM_RETRY_BACKOFF};

fn assert_backoff(before: jiff::Timestamp, outcome: TimerOutcome) {
    let at = match outcome {
        TimerOutcome::RescheduleAt(at) => Some(at),
        TimerOutcome::Fired | TimerOutcome::CancelledRace | TimerOutcome::Exhausted => None,
    }
    .expect("retry backoff returns RescheduleAt");
    let expected = clock::after(before, SYSTEM_RETRY_BACKOFF);
    assert!(
        at.duration_since(expected).abs() < jiff::SignedDuration::from_secs(1),
        "expected reschedule near {expected}, got {at}"
    );
}

fn assert_event_code(capture: &Capture, event: &str) {
    let logged = capture
        .events()
        .into_iter()
        .find(|ev| ev.field("event") == Some(event))
        .expect("expected warning event to be logged");
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INTERNAL_DB_UNAVAILABLE.as_str())
    );
}

fn rescheduled_at(outcome: TimerOutcome) -> jiff::Timestamp {
    match outcome {
        TimerOutcome::RescheduleAt(at) => Some(at),
        TimerOutcome::Fired | TimerOutcome::CancelledRace | TimerOutcome::Exhausted => None,
    }
    .expect("active healthy run tick must reschedule")
}

fn assert_single_run_probe(ran: &afd_db::test_util::statements::Ran, label: &str) {
    assert_eq!(ran.total(), 1, "{label}: {:?}", ran.statements());
    assert_eq!(ran.calls_containing("FROM loops.runs"), 1);
    assert_eq!(ran.calls_containing("MIN(heartbeat_expires_at)"), 0);
    assert_eq!(ran.calls_containing("expired_conns"), 0);
    assert_eq!(ran.calls_containing("reaped AS"), 0);
}

#[tokio::test]
async fn idle_connected_runner_parks_and_active_healthy_run_runs_single_probe() {
    let (database, owner) = counted_database().await;
    let api_db = database.open(DbRole::Api, &[]).await;
    let bus = afd_bus::test_util::unreachable();
    let runners = Runners::new(api_db.clone(), Entropy::new());
    let runs = Runs::new(api_db.clone(), bus.clone(), Entropy::new());
    let handler = handler_with(api_db.clone(), bus.clone(), runners.clone(), runs);

    // Timeline A (idle cluster, 0 runners and then 1 open healthy runner with 0 active runs):
    // 1 `next_reap_expiry` probe -> `TimerOutcome::Fired` (parks forever; 0 reschedules).
    let empty_window = Window::open(&owner).await;
    assert_eq!(handler.handle_expiry_reaper().await, TimerOutcome::Fired);
    assert_single_run_probe(&empty_window.close().await, "empty cluster parks");

    let (runner_id, confirmed) = open_healthy_connection(&runners, "timer-healthy-host").await;
    let idle_conn_window = Window::open(&owner).await;
    assert_eq!(handler.handle_expiry_reaper().await, TimerOutcome::Fired);
    assert_single_run_probe(
        &idle_conn_window.close().await,
        "idle connected runner must park with 1 probe and 0 reschedules",
    );

    // Timeline B (active healthy run): `Runs::issue` arms `ExpiryReaper` at `heartbeat_expires_at`,
    // and `handle_expiry_reaper` runs 1 `next_reap_expiry` query (0 connection probes, 0 reap CTEs).
    let (_fleet, _run_id) = issue_active_run_on_connection(
        &api_db,
        &bus,
        &runner_id,
        confirmed.authority,
        "expiry-healthy-fleet",
    )
    .await;
    let armed_delay = afd_cron::timer::claim::next_due_delay(&api_db)
        .await
        .expect("read armed expiry_reaper delay")
        .expect("Runs::issue must arm ExpiryReaper at the run's heartbeat expiry");
    let expected_delay = clock::elapsed(clock::now(), confirmed.heartbeat_expires_at);
    assert!(
        armed_delay.abs_diff(expected_delay) < Duration::from_secs(2),
        "expected armed delay near {expected_delay:?}, got {armed_delay:?}"
    );

    let active_window = Window::open(&owner).await;
    let outcome = handler.handle_expiry_reaper().await;
    let ran = active_window.close().await;

    api_db.close().await;
    owner.close().await;
    database.cleanup().await;

    let next_at = rescheduled_at(outcome);
    let expected = confirmed.heartbeat_expires_at;
    assert!(
        next_at.duration_since(expected).abs() < jiff::SignedDuration::from_millis(50),
        "expected reschedule near {expected}, got {next_at}"
    );
    assert_single_run_probe(&ran, "active healthy run tick must run 1 probe only");
}

#[tokio::test]
async fn expired_connection_with_active_run_reaps_wakes_and_parks() {
    let (database, owner) = counted_database().await;
    let api_db = database.open(DbRole::Api, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let runners = Runners::new(api_db.clone(), Entropy::new());
    let runs = Runs::new(api_db.clone(), bus.clone(), Entropy::new());
    let (runner_id, confirmed) = open_healthy_connection(&runners, "timer-expired-host").await;
    let conn_id = confirmed.authority.connection().clone();
    let (_fleet, _run_id) = issue_active_run_on_connection(
        &api_db,
        &bus,
        &runner_id,
        confirmed.authority,
        "expiry-reaped-fleet",
    )
    .await;
    let mut wake_sub = bus.subscribe(&Subject::LaneReady).await.expect("subscribe");

    afd_runner::connections::test_util::set_heartbeat_expiry(
        &runners,
        &conn_id,
        clock::before(clock::now(), Duration::from_secs(5)),
    )
    .await
    .expect("expire connection");

    let handler = handler_with(api_db.clone(), bus, runners.clone(), runs.clone());
    let window = Window::open(&owner).await;
    let outcome = handler.handle_expiry_reaper().await;
    let ran = window.close().await;

    let after_conn = runners
        .next_connection_expiry()
        .await
        .expect("probe connection after reap");
    let after_runs = runs
        .next_reap_expiry()
        .await
        .expect("probe runs after reap");
    tokio::time::timeout(Duration::from_secs(2), wake_sub.recv())
        .await
        .expect("fleet wake published after connection reap")
        .expect("wake message");

    api_db.close().await;
    owner.close().await;
    database.cleanup().await;

    assert_eq!(outcome, TimerOutcome::Fired);
    assert_eq!(
        after_conn.earliest, None,
        "expired connection must be closed"
    );
    assert_eq!(after_runs.earliest, None, "active run must be reaped");
    assert_eq!(ran.calls_containing("expired_conns"), 1);
    assert_eq!(ran.calls_containing("reaped AS"), 1);
    assert_eq!(ran.calls_containing("AS earliest"), 2);
    assert_eq!(ran.calls_containing("MIN(heartbeat_expires_at)"), 0);
}

#[tokio::test]
async fn probe_and_reap_failures_log_and_back_off() {
    let (database, owner) = counted_database().await;
    let api_db = database.open(DbRole::Api, &[]).await;
    let bus = afd_bus::test_util::unreachable();
    let healthy_runners = Runners::new(api_db.clone(), Entropy::new());
    let healthy_runs = Runs::new(api_db.clone(), bus.clone(), Entropy::new());
    let offline_runners = Runners::new(afd_db::test_util::unreachable_db(), Entropy::new());
    let offline_runs = Runs::new(
        afd_db::test_util::unreachable_db(),
        bus.clone(),
        Entropy::new(),
    );
    let (runner_id, confirmed) =
        open_healthy_connection(&healthy_runners, "timer-probe-fault-host").await;
    let conn_id = confirmed.authority.connection().clone();

    // Unreachable `runs`: pre-probe fails, logs `timer_run_next_expiry_failed` +
    // `timer_expiry_reaper_failed`, and returns `SYSTEM_RETRY_BACKOFF`.
    let run_fault_capture = Capture::install();
    let run_fault_handler = handler_with(
        api_db.clone(),
        bus.clone(),
        healthy_runners.clone(),
        offline_runs,
    );
    let before = clock::now();
    let outcome = run_fault_handler.handle_expiry_reaper().await;
    assert_backoff(before, outcome);
    assert_event_code(&run_fault_capture, "timer_run_next_expiry_failed");
    assert_event_code(&run_fault_capture, "timer_expiry_reaper_failed");
    drop(run_fault_capture);

    // Expired connection with active run + unreachable `runners`: pre-probe sees overdue run,
    // connection reap logs `timer_connection_expiry_reaper_failed`, run reap still runs, and
    // outcome reschedules bounded by `SYSTEM_REARM_FLOOR`..=`SYSTEM_RETRY_BACKOFF`.
    let (_fleet, _run_id) = issue_active_run_on_connection(
        &api_db,
        &bus,
        &runner_id,
        confirmed.authority,
        "expiry-fault-fleet",
    )
    .await;
    afd_runner::connections::test_util::set_heartbeat_expiry(
        &healthy_runners,
        &conn_id,
        clock::before(clock::now(), Duration::from_secs(5)),
    )
    .await
    .expect("expire connection");

    let conn_fault_capture = Capture::install();
    let conn_fault_handler = handler_with(api_db.clone(), bus, offline_runners, healthy_runs);
    let window = Window::open(&owner).await;
    let before = clock::now();
    let outcome = conn_fault_handler.handle_expiry_reaper().await;
    let ran = window.close().await;
    let retry_at = rescheduled_at(outcome);
    let floor = clock::after(before, SYSTEM_REARM_FLOOR);
    let cap = clock::after(before, SYSTEM_RETRY_BACKOFF + Duration::from_secs(1));
    assert!(
        retry_at >= floor && retry_at <= cap,
        "expected reschedule in [{floor}, {cap}], got {retry_at}"
    );
    assert_eq!(ran.calls_containing("reaped AS"), 1);
    assert_event_code(&conn_fault_capture, "timer_connection_expiry_reaper_failed");

    api_db.close().await;
    owner.close().await;
    database.cleanup().await;
}
