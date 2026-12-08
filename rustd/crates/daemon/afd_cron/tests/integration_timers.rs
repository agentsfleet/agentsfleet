//! Multi-replica PostgreSQL timer dispatcher contention and NATS-outage fallback proofs.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_observability::test_util::Capture as MetricsCapture;
use afd_cron::{
    CancelCondition, NewTimer, TimerDispatcher, TimerStore, TimerType, TurnTimerHandler,
};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_db::{Db, DbRole};
use afd_turns::Turns;
use jiff::{SignedDuration, Timestamp};
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;

const SEEDED_AT: Timestamp = Timestamp::constant(1_760_000_000, 0);

struct TimerFixture {
    handle: TestDatabase,
    database: Db,
    tenant: Uuid7,
    workspace: Uuid7,
    fleet: Uuid7,
}

impl TimerFixture {
    async fn seed() -> Self {
        let handle = TestDatabase::shared();
        let database = handle.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let workspace = mint_id();
        let fleet = mint_id();
        let mut conn = database.acquire().await.expect("pooled connection");
        TenantSeed::new(&tenant)
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&fleet, &workspace, &tenant, "active")
            .name("timers-integration-fixture")
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
        Self {
            handle,
            database,
            tenant,
            workspace,
            fleet,
        }
    }

    async fn turn_count(&self) -> i64 {
        let mut conn = self.database.acquire().await.expect("pooled connection");
        sqlx::query_scalar(
            "SELECT count(*) FROM thread.turns WHERE thread_id = $1 AND producer IS NOT NULL",
        )
        .bind(&self.fleet)
        .fetch_one(&mut *conn)
        .await
        .expect("count turns")
    }

    async fn cleanup(self) {
        for (sql, id) in [
            ("DELETE FROM fleet.fleets WHERE id = $1", &self.fleet),
            (
                "DELETE FROM identity.workspaces WHERE id = $1",
                &self.workspace,
            ),
            ("DELETE FROM identity.tenants WHERE id = $1", &self.tenant),
        ] {
            let _ = sqlx::query(sql)
                .bind(id)
                .execute(&mut *self.database.acquire().await.expect("pooled connection"))
                .await;
        }
        self.handle.cleanup().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_one_shot_timer_fires_once_under_contention() {
    let metrics = MetricsCapture::install();
    let before_fired = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "one_shot"), ("outcome", "fired")],
    );
    let before_lag = metrics.histogram_count(
        "agentsfleet_timers_fire_lag_seconds",
        &[("timer_type", "one_shot"), ("exact_timing", "false")],
    );

    let fixture = TimerFixture::seed().await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let store = TimerStore::new(fixture.database.clone(), bus.clone(), Entropy::new());
    let past = af_core::clock::now()
        .checked_sub(SignedDuration::from_secs(2))
        .expect("past instant");
    let created = store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt: "wake up under 100-way contention",
            fire_at: past,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("create due timer");

    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let handler = Arc::new(TurnTimerHandler::new(turns));
    let dispatcher = Arc::new(TimerDispatcher::new(fixture.database.clone(), handler));

    const CALLERS: usize = 100;
    let barrier = Arc::new(Barrier::new(CALLERS));
    let mut handles = Vec::with_capacity(CALLERS);
    for _ in 0..CALLERS {
        let barrier = Arc::clone(&barrier);
        let dispatcher = Arc::clone(&dispatcher);
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            dispatcher
                .claim_and_dispatch_once()
                .await
                .expect("dispatcher claim succeeds under contention")
        }));
    }

    let mut total_claimed = 0usize;
    for handle in handles {
        total_claimed += handle.await.expect("join claim task");
    }
    assert_eq!(
        total_claimed, 1,
        "exactly one of 100 barrier callers claims the timer"
    );
    assert_eq!(
        fixture.turn_count().await,
        1,
        "exactly one turn written across 100 concurrent dispatchers"
    );

    let (fired_at, fired_count): (Option<jiff_sqlx::Timestamp>, i32) =
        sqlx::query_as("SELECT fired_at, fired_count FROM thread.timers WHERE id = $1")
            .bind(&created.id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("pooled connection"))
            .await
            .expect("read fired timer");
    assert!(fired_at.is_some(), "fired_at stamped once");
    assert_eq!(fired_count, 1, "fired_count incremented once");

    let after_fired = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "one_shot"), ("outcome", "fired")],
    );
    let after_lag = metrics.histogram_count(
        "agentsfleet_timers_fire_lag_seconds",
        &[("timer_type", "one_shot"), ("exact_timing", "false")],
    );
    assert_eq!(
        after_fired - before_fired,
        1,
        "agentsfleet_timers_fired_total{{outcome=\"fired\"}} increments once"
    );
    assert_eq!(
        after_lag - before_lag,
        1,
        "agentsfleet_timers_fire_lag_seconds records one observation"
    );

    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_timer_dispatcher_recovers_when_nats_wake_is_dropped() {
    let fixture = TimerFixture::seed().await;
    // Unreachable bus drops every `af.timers.wake` publish so recovery depends solely
    // on the dispatcher's bounded PostgreSQL poll.
    let unreachable_bus = afd_bus::test_util::unreachable();
    let store = TimerStore::new(
        fixture.database.clone(),
        unreachable_bus.clone(),
        Entropy::new(),
    );
    let turns = Turns::for_tests(fixture.database.clone(), unreachable_bus);
    let handler = Arc::new(TurnTimerHandler::new(turns));

    let token = CancellationToken::new();
    let dispatcher = TimerDispatcher::new(fixture.database.clone(), handler)
        .with_max_poll(Duration::from_millis(120))
        .with_wake_debounce(Duration::ZERO);
    let runner = tokio::spawn(dispatcher.run(None, token.clone()));

    let soon = af_core::clock::now()
        .checked_add(SignedDuration::from_millis(180))
        .expect("soon instant");
    let created = store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt: "recover without nats wake",
            fire_at: soon,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("create timer with dropped nats wake");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while fixture.turn_count().await == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "dispatcher must fire timer on bounded poll when NATS wake is dropped"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    token.cancel();
    runner.await.expect("dispatcher stops cleanly");

    let fired_at: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT fired_at FROM thread.timers WHERE id = $1")
            .bind(&created.id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("pooled connection"))
            .await
            .expect("read timer");
    assert!(fired_at.is_some(), "timer fired via bounded poll");
    assert_eq!(fixture.turn_count().await, 1);

    fixture.cleanup().await;
}
