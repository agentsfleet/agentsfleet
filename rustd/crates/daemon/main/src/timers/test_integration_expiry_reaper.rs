//! Live-database `pg_stat_statements` proofs for `ExpiryReaper` pre-probing and selective sweeps.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet fixture setup preconditions fail loudly"
)]

use std::time::Duration;

use af_core::{clock, error_code, id::Uuid7, test_util::trace::Capture};
use af_crypto::entropy::Entropy;
use af_wire::turn::TurnKind;
use afd_bus::Subject;
use afd_cron::TimerOutcome;
use afd_db::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{FleetSeed, TenantSeed, WorkspaceSeed, mint_id};
use afd_fleet::run::Runs;
use afd_runner::{Runners, capacity::authority::Authority};
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use super::SYSTEM_RETRY_BACKOFF;
use super::test_integration_timers::{handler_with, open_healthy_connection};

async fn seed_expiry_reaper_fleet(api_db: &afd_db::Db) -> (Uuid7, Uuid7) {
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
    .name("expiry-reaper-fleet")
    .tags(&[])
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("seed fleet");
    (workspace, fleet)
}

async fn bind_fleet_lane_to_connection(
    api_db: &afd_db::Db,
    bus: &afd_bus::Handle,
    runner_id: &Uuid7,
    authority: Authority,
) -> Uuid7 {
    let (workspace, fleet) = seed_expiry_reaper_fleet(api_db).await;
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
    fleet
}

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
    .expect("healthy runner tick must reschedule")
}

fn assert_probe_only(ran: &afd_db::test_util::statements::Ran, label: &str) {
    assert_eq!(ran.total(), 2, "{label}: {:?}", ran.statements());
    assert_eq!(ran.calls_containing("expired_conns"), 0);
    assert_eq!(ran.calls_containing("reaped AS"), 0);
}

#[tokio::test]
async fn healthy_expiry_reaper_tick_skips_reap_ctes() {
    let (database, owner) = counted_database().await;
    let api_db = database.open(DbRole::Api, &[]).await;
    let bus = afd_bus::test_util::unreachable();
    let runners = Runners::new(api_db.clone(), Entropy::new());
    let runs = Runs::new(api_db.clone(), bus.clone(), Entropy::new());
    let handler = handler_with(api_db.clone(), bus, runners.clone(), runs);

    let idle_window = Window::open(&owner).await;
    assert_eq!(handler.handle_expiry_reaper().await, TimerOutcome::Fired);
    assert_probe_only(&idle_window.close().await, "idle tick runs 2 probes only");

    let (_runner_id, confirmed) = open_healthy_connection(&runners, "timer-healthy-host").await;
    let window = Window::open(&owner).await;
    let outcome = handler.handle_expiry_reaper().await;
    let ran = window.close().await;

    api_db.close().await;
    owner.close().await;
    database.cleanup().await;

    let next_at = rescheduled_at(outcome);
    let expected = confirmed.heartbeat_expires_at;
    assert!(
        next_at.duration_since(expected).abs() < jiff::SignedDuration::from_millis(50),
        "expected reschedule near {expected}, got {next_at}"
    );
    assert_probe_only(&ran, "healthy tick must execute only the 2 MIN() probes");
    assert_eq!(ran.calls_containing("MIN(heartbeat_expires_at)"), 1);
    assert_eq!(ran.calls_containing("FROM loops.runs"), 1);
}

#[tokio::test]
async fn expired_connection_tick_reaps_wakes_and_reprobes() {
    let (database, owner) = counted_database().await;
    let api_db = database.open(DbRole::Api, &[]).await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let runners = Runners::new(api_db.clone(), Entropy::new());
    let runs = Runs::new(api_db.clone(), bus.clone(), Entropy::new());
    let (runner_id, confirmed) = open_healthy_connection(&runners, "timer-expired-host").await;
    let conn_id = confirmed.authority.connection().clone();
    let _fleet =
        bind_fleet_lane_to_connection(&api_db, &bus, &runner_id, confirmed.authority).await;
    let mut wake_sub = bus.subscribe(&Subject::LaneReady).await.expect("subscribe");

    afd_runner::connections::test_util::set_heartbeat_expiry(
        &runners,
        &conn_id,
        clock::before(clock::now(), Duration::from_secs(5)),
    )
    .await
    .expect("expire connection");

    let handler = handler_with(api_db.clone(), bus, runners.clone(), runs);
    let window = Window::open(&owner).await;
    let outcome = handler.handle_expiry_reaper().await;
    let ran = window.close().await;

    let after = runners
        .next_connection_expiry()
        .await
        .expect("probe after reap");
    tokio::time::timeout(Duration::from_secs(2), wake_sub.recv())
        .await
        .expect("fleet wake published after connection reap")
        .expect("wake message");

    api_db.close().await;
    owner.close().await;
    database.cleanup().await;

    assert_eq!(outcome, TimerOutcome::Fired);
    assert_eq!(after.earliest, None, "expired connection must be closed");
    assert_eq!(ran.calls_containing("expired_conns"), 1);
    assert_eq!(ran.calls_containing("reaped AS"), 1);
    assert_eq!(ran.calls_containing("MIN(heartbeat_expires_at)"), 2);
}

#[tokio::test]
async fn probe_failure_on_either_side_logs_attempts_reap_and_backs_off() {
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
    let _ = open_healthy_connection(&healthy_runners, "timer-probe-fault-host").await;

    let run_fault_capture = Capture::install();
    let run_fault_handler = handler_with(
        api_db.clone(),
        bus.clone(),
        healthy_runners.clone(),
        offline_runs,
    );
    let window = Window::open(&owner).await;
    let before = clock::now();
    let outcome = run_fault_handler.handle_expiry_reaper().await;
    let ran = window.close().await;
    assert_backoff(before, outcome);
    assert_eq!(ran.calls_containing("expired_conns"), 0);
    assert_event_code(&run_fault_capture, "timer_run_next_expiry_failed");
    assert_event_code(&run_fault_capture, "timer_expiry_reaper_failed");
    drop(run_fault_capture);

    let conn_fault_capture = Capture::install();
    let conn_fault_handler = handler_with(api_db.clone(), bus, offline_runners, healthy_runs);
    let window = Window::open(&owner).await;
    let before = clock::now();
    let outcome = conn_fault_handler.handle_expiry_reaper().await;
    let ran = window.close().await;
    assert_backoff(before, outcome);
    assert_eq!(ran.calls_containing("reaped AS"), 0);
    assert_event_code(&conn_fault_capture, "timer_connection_next_expiry_failed");
    assert_event_code(&conn_fault_capture, "timer_connection_expiry_reaper_failed");

    api_db.close().await;
    owner.close().await;
    database.cleanup().await;
}
