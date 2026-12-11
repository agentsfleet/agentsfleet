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
    CancelCondition, NewSchedule, NewTimer, Schedules, Source, TimerDispatcher, TimerStore,
    TimerType, TurnTimerHandler,
};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_db::{Db, DbRole};
use afd_turns::Turns;
use jiff::{SignedDuration, Timestamp};
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;

const SEEDED_AT: Timestamp = Timestamp::constant(1_760_000_000, 0);

/// `TimerDispatcher` polls the shared `thread.timers` table cluster-wide, so
/// concurrent dispatcher tests inside one process must serialize their claims.
static DISPATCHER_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
        // Cancel any lingering due test timers left by earlier non-cleaning binaries
        // in the shared Postgres lane so dispatcher claim counts measure only this test.
        sqlx::query(
            "UPDATE thread.timers SET cancelled_at = statement_timestamp() \
             WHERE fired_at IS NULL AND cancelled_at IS NULL",
        )
        .execute(&mut *conn)
        .await
        .expect("quiesce prior test timers");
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
            "SELECT (SELECT count(*) FROM exec.inbox WHERE fleet_id = $1 AND producer IS NOT NULL) \
                  + (SELECT count(*) FROM exec.messages WHERE fleet_id = $1 AND producer IS NOT NULL)",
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
            sqlx::query(sql)
                .bind(id)
                .execute(&mut *self.database.acquire().await.expect("pooled connection"))
                .await
                .expect("timer fixture cleanup delete");
        }
        self.handle.cleanup().await;
    }
}

const CONTENTION_CALLERS: usize = 100;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_one_shot_timer_fires_once_under_contention() {
    let _serial = DISPATCHER_SERIAL.lock().await;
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

    let barrier = Arc::new(Barrier::new(CONTENTION_CALLERS));
    let mut tasks = Vec::with_capacity(CONTENTION_CALLERS);
    for _ in 0..CONTENTION_CALLERS {
        let barrier = Arc::clone(&barrier);
        let dispatcher = Arc::clone(&dispatcher);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            dispatcher
                .claim_and_dispatch_once()
                .await
                .expect("dispatcher claim succeeds under contention")
        }));
    }

    let mut total_claimed = 0usize;
    for task in tasks {
        total_claimed += task.await.expect("join claim task");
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
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
    // Unreachable bus drops the writer's `af.timers.wake` publish so recovery depends
    // solely on bus gap delivery (`Received::Gap`) with zero idle polling.
    let unreachable_bus = afd_bus::test_util::unreachable();
    let (bus, server) = afd_bus::test_util::detached().expect("detached bus");
    let wake = bus
        .subscribe(&afd_bus::Subject::TimersWake)
        .await
        .expect("subscribe timers wake");
    let store = TimerStore::new(
        fixture.database.clone(),
        unreachable_bus.clone(),
        Entropy::new(),
    );
    let turns = Turns::for_tests(fixture.database.clone(), unreachable_bus);
    let handler = Arc::new(TurnTimerHandler::new(turns));

    let token = CancellationToken::new();
    let dispatcher = TimerDispatcher::new(fixture.database.clone(), handler)
        .with_bus(bus)
        .with_wake_debounce(Duration::ZERO);
    let runner = tokio::spawn(dispatcher.run(Some(wake), token.clone()));

    let soon = af_core::clock::now()
        .checked_add(SignedDuration::from_millis(80))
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

    tokio::time::sleep(Duration::from_millis(120)).await;
    server.gap(&afd_bus::Subject::TimersWake);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while fixture.turn_count().await == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "dispatcher must fire timer on bus gap when NATS wake is dropped"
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

/// Dimension 3.2: `max_iterations` halts recurring fires with `outcome = "exhausted"`,
/// and `daemon = false` crons cancel on task end while `daemon = true` crons survive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_bounded_and_task_scoped_crons_stop_cleanly() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let metrics = MetricsCapture::install();
    let before_exhausted = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "cron"), ("outcome", "exhausted")],
    );

    let fixture = TimerFixture::seed().await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let store = TimerStore::new(fixture.database.clone(), bus.clone(), Entropy::new());
    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let handler = Arc::new(TurnTimerHandler::new(turns));
    let dispatcher = TimerDispatcher::new(fixture.database.clone(), handler);

    let past = af_core::clock::now()
        .checked_sub(SignedDuration::from_secs(5))
        .expect("past instant");

    // Bounded cron with `max_iterations = 2`: fire three due intervals -> only 2 turns admitted.
    let bounded = store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::Cron,
            prompt: "bounded recurring check",
            fire_at: past,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: Some("*/5 * * * *"),
            timezone: Some("UTC"),
            exact_timing: true,
            max_iterations: Some(2),
            daemon: true,
            created_by_run_id: None,
        })
        .await
        .expect("create bounded cron");

    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("fire 1"),
        1
    );
    sqlx::query("UPDATE thread.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1")
        .bind(&bounded.id)
        .execute(&mut *fixture.database.acquire().await.expect("db conn"))
        .await
        .expect("backdate bounded cron for iteration 2");
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("fire 2"),
        1
    );

    // Attempt a third interval — row is already stamped fired_at so dispatcher claims 0.
    sqlx::query("UPDATE thread.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1")
        .bind(&bounded.id)
        .execute(&mut *fixture.database.acquire().await.expect("db conn"))
        .await
        .expect("backdate bounded cron for iteration 3");
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("fire 3"),
        0
    );
    assert_eq!(
        fixture.turn_count().await,
        2,
        "must never fire a third turn"
    );

    let (fired_at, fired_count): (Option<jiff_sqlx::Timestamp>, i32) =
        sqlx::query_as("SELECT fired_at, fired_count FROM thread.timers WHERE id = $1")
            .bind(&bounded.id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
            .await
            .expect("read bounded cron");
    assert!(fired_at.is_some(), "exhausted cron stamps fired_at");
    assert_eq!(fired_count, 2);

    let after_exhausted = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "cron"), ("outcome", "exhausted")],
    );
    assert_eq!(
        after_exhausted - before_exhausted,
        1,
        "agentsfleet_timers_fired_total{{timer_type=\"cron\", outcome=\"exhausted\"}} increments once"
    );

    verify_task_scoped_cron_cancellation(&fixture, &store).await;
    fixture.cleanup().await;
}

async fn seed_durable_task_for_timer_test(fixture: &TimerFixture) -> Uuid7 {
    let task_id = mint_id();
    let item_id = mint_id();
    let turn_id = mint_id();
    let binding_key = mint_id();
    let mut conn = fixture.database.acquire().await.expect("db conn");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("begin durable task seed tx");
    sqlx::query("SET CONSTRAINTS ALL DEFERRED")
        .execute(&mut *tx)
        .await
        .expect("defer mutual durable task constraints");
    sqlx::query(
        "INSERT INTO fleet.durable_task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, \
          binding_digest, action, durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 0, 'digest', 'create', $6, now(), now())",
    )
    .bind(&item_id)
    .bind(&fixture.fleet)
    .bind(&fixture.workspace)
    .bind(&turn_id)
    .bind(&binding_key)
    .bind(&task_id)
    .execute(&mut *tx)
    .await
    .expect("seed durable task item");
    sqlx::query(
        "INSERT INTO exec.lanes \
         (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, $2, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&task_id)
    .bind(&fixture.fleet)
    .bind(&fixture.workspace)
    .bind(&fixture.tenant)
    .execute(&mut *tx)
    .await
    .expect("seed durable task lane");
    sqlx::query(
        "INSERT INTO fleet.durable_tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, \
          title, objective, questions, goal_digest, target, status, \
          resource_version, generation, stop_generation, input_sequence, covered_input_sequence, \
          effect_cursor, confirmed_effect_watermark, used_model_nanos, \
          used_running_nanos, used_runs, used_publications, used_decision_calls, \
          created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, \
                 'task scoped timer test', 'verify daemon=false cancellation', '[]'::jsonb, 'digest', '{}'::jsonb, 'running', \
                 1, 1, 0, 0, 0, \
                 0, 0, 0, \
                 0, 0, 0, 0, \
                 now(), now())",
    )
    .bind(&task_id)
    .bind(&fixture.fleet)
    .bind(&fixture.workspace)
    .bind(&fixture.tenant)
    .bind(&item_id)
    .execute(&mut *tx)
    .await
    .expect("seed durable task");
    tx.commit().await.expect("commit durable task seed");
    task_id
}

async fn verify_task_scoped_cron_cancellation(fixture: &TimerFixture, store: &TimerStore) {
    let task_id = seed_durable_task_for_timer_test(fixture).await;
    let future = af_core::clock::now()
        .checked_add(SignedDuration::from_secs(300))
        .expect("future instant");
    let task_scoped = store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: Some(&task_id),
            timer_type: TimerType::Cron,
            prompt: "task-scoped cron",
            fire_at: future,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: Some("*/5 * * * *"),
            timezone: Some("UTC"),
            exact_timing: false,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("create task-scoped cron");
    let persistent = store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: Some(&task_id),
            timer_type: TimerType::Cron,
            prompt: "daemon cron",
            fire_at: future,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: Some("*/5 * * * *"),
            timezone: Some("UTC"),
            exact_timing: false,
            max_iterations: None,
            daemon: true,
            created_by_run_id: None,
        })
        .await
        .expect("create daemon cron");

    let mut conn = fixture.database.acquire().await.expect("db conn");
    let cancelled = TimerStore::cancel_for_task(&mut conn, &task_id)
        .await
        .expect("cancel task-scoped timers");
    assert_eq!(
        cancelled, 1,
        "only daemon = false timer cancels on task end"
    );

    let scoped_cancelled: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT cancelled_at FROM thread.timers WHERE id = $1")
            .bind(&task_scoped.id)
            .fetch_one(&mut *conn)
            .await
            .expect("read task-scoped timer");
    let daemon_cancelled: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT cancelled_at FROM thread.timers WHERE id = $1")
            .bind(&persistent.id)
            .fetch_one(&mut *conn)
            .await
            .expect("read daemon timer");
    assert!(scoped_cancelled.is_some(), "task-scoped cron cancelled");
    assert!(daemon_cancelled.is_none(), "daemon cron stays live");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_once_schedule_timer_emits_schedule_fire_and_retires_row() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let schedules = Schedules::new(fixture.database.clone(), Entropy::new()).with_bus(bus.clone());
    let created = schedules
        .create(
            &fixture.workspace,
            NewSchedule {
                fleet: &fixture.fleet,
                source: Source::Api,
                cron: "0 9 * * *",
                timezone: "UTC",
                message: "one-off morning digest",
                once: true,
                exact_timing: true,
                max_iterations: None,
                daemon: true,
            },
            af_core::clock::now(),
        )
        .await
        .expect("create once schedule query")
        .expect("create once schedule accepted");

    // Backdate the armed timer so the dispatcher claims it immediately.
    sqlx::query(
        "UPDATE thread.timers SET fire_at = statement_timestamp() - interval '1 second' \
         WHERE schedule_id = $1",
    )
    .bind(&created.schedule_id)
    .execute(&mut *fixture.database.acquire().await.expect("db conn"))
    .await
    .expect("backdate once schedule timer");

    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let handler = Arc::new(TurnTimerHandler::new(turns));
    let dispatcher = TimerDispatcher::new(fixture.database.clone(), handler);
    assert_eq!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("fire once schedule"),
        1
    );

    let (producer, producer_key, body): (String, String, serde_json::Value) = sqlx::query_as(
        "SELECT producer, producer_key, request_json FROM exec.inbox WHERE fleet_id = $1",
    )
    .bind(&fixture.fleet)
    .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
    .await
    .expect("read admitted schedule turn");
    assert_eq!(producer, afd_turns::Producer::ScheduleFire.as_str());
    assert_eq!(
        producer_key,
        format!(
            "{}:{}:once",
            fixture.fleet.as_str(),
            created.schedule_id.as_str()
        )
    );
    assert_eq!(
        body.get("message").and_then(serde_json::Value::as_str),
        Some("one-off morning digest")
    );
    let schedule_obj = body.get("schedule").expect("schedule object present");
    assert_eq!(
        schedule_obj
            .get("schedule_id")
            .and_then(serde_json::Value::as_str),
        Some(created.schedule_id.as_str())
    );
    assert!(
        schedule_obj
            .get("description")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|desc| !desc.is_empty()),
        "schedule description populated: {body}"
    );

    let remaining_schedules: i64 =
        sqlx::query_scalar("SELECT count(*) FROM fleet.schedules WHERE id = $1")
            .bind(&created.schedule_id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
            .await
            .expect("count remaining schedules");
    assert_eq!(remaining_schedules, 0, "once schedule retired after firing");

    fixture.cleanup().await;
}

#[derive(Debug)]
struct FailOnceHandler {
    attempts: std::sync::atomic::AtomicUsize,
    failing: TurnTimerHandler,
    inner: TurnTimerHandler,
}

#[async_trait::async_trait]
impl afd_cron::TimerHandler for FailOnceHandler {
    async fn handle_one_shot(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        if self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            == 0
        {
            return self.failing.handle_one_shot(timer).await;
        }
        self.inner.handle_one_shot(timer).await
    }

    async fn handle_cron(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.inner.handle_cron(timer).await
    }

    async fn handle_system(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.inner.handle_system(timer).await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_one_shot_timer_retries_after_transient_handler_error() {
    let _serial = DISPATCHER_SERIAL.lock().await;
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
            prompt: "must survive transient admission error",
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

    let failing_turns = Turns::for_tests(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
    );
    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let handler = Arc::new(FailOnceHandler {
        attempts: std::sync::atomic::AtomicUsize::new(0),
        failing: TurnTimerHandler::new(failing_turns),
        inner: TurnTimerHandler::new(turns),
    });
    let dispatcher = TimerDispatcher::new(fixture.database.clone(), handler);

    // First dispatch fails transiently: timer must remain unfired and retryable.
    assert_eq!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("first try"),
        1
    );
    let (fired_at_after_err, count_after_err): (Option<jiff_sqlx::Timestamp>, i32) =
        sqlx::query_as("SELECT fired_at, fired_count FROM thread.timers WHERE id = $1")
            .bind(&created.id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
            .await
            .expect("read timer after failure");
    assert!(
        fired_at_after_err.is_none(),
        "failed delivery leaves fired_at NULL"
    );
    assert_eq!(count_after_err, 0, "failed delivery leaves fired_count 0");
    assert_eq!(fixture.turn_count().await, 0);

    // Retry backoff prevents immediate 0ms spin-loops; after 1s the retry succeeds.
    assert_eq!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("backoff holds"),
        0
    );
    tokio::time::sleep(Duration::from_millis(1_100)).await;

    // Second dispatch succeeds: turn admitted once and fired_at stamped.
    assert_eq!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("retry succeeds"),
        1
    );
    let (fired_at_after_ok, count_after_ok): (Option<jiff_sqlx::Timestamp>, i32) =
        sqlx::query_as("SELECT fired_at, fired_count FROM thread.timers WHERE id = $1")
            .bind(&created.id)
            .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
            .await
            .expect("read timer after retry");
    assert!(
        fired_at_after_ok.is_some(),
        "successful delivery stamps fired_at"
    );
    assert_eq!(count_after_ok, 1);
    assert_eq!(fixture.turn_count().await, 1);

    fixture.cleanup().await;
}

#[derive(Debug)]
struct StaleTakeoverHandler {
    database: Db,
    takeover_dispatcher: Arc<TimerDispatcher>,
    failing: Option<TurnTimerHandler>,
    extra_advances: usize,
}

#[async_trait::async_trait]
impl afd_cron::TimerHandler for StaleTakeoverHandler {
    async fn handle_one_shot(
        &self,
        _timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        Ok(afd_cron::TimerOutcome::Fired)
    }

    async fn handle_cron(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        // Simulate lease expiry while this replica's handler is still running,
        // then let another replica reclaim and advance the cron timer.
        for _ in 0..=self.extra_advances {
            sqlx::query(
                "UPDATE thread.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1",
            )
            .bind(&timer.id)
            .execute(&mut *self.database.acquire().await.expect("db conn"))
            .await
            .expect("expire lease for takeover");
            assert_eq!(
                self.takeover_dispatcher
                    .claim_and_dispatch_once()
                    .await
                    .expect("takeover replica advances cron"),
                1
            );
        }
        if let Some(failing) = &self.failing {
            failing.handle_cron(timer).await
        } else {
            Ok(afd_cron::TimerOutcome::Fired)
        }
    }

    async fn handle_system(
        &self,
        _timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        Ok(afd_cron::TimerOutcome::Fired)
    }
}

async fn read_cron_state(database: &Db, id: &Uuid7) -> (Timestamp, i32) {
    let (fire_at, count): (jiff_sqlx::Timestamp, i32) =
        sqlx::query_as("SELECT fire_at, fired_count FROM thread.timers WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *database.acquire().await.expect("db conn"))
            .await
            .expect("read cron state");
    (fire_at.to_jiff(), count)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_stale_cron_claim_cannot_overwrite_newer_progress() {
    let _serial = DISPATCHER_SERIAL.lock().await;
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
            timer_type: TimerType::Cron,
            prompt: "cron guarded by claim CAS",
            fire_at: past,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: Some("*/5 * * * *"),
            timezone: Some("UTC"),
            exact_timing: true,
            max_iterations: None,
            daemon: true,
            created_by_run_id: None,
        })
        .await
        .expect("create due cron timer");

    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let takeover = Arc::new(TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(TurnTimerHandler::new(turns)),
    ));
    let failing = TurnTimerHandler::new(Turns::for_tests(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
    ));

    // Case 1: Stale failure must NOT rewind `fired_count` or `fire_at` after replica B advances 0 -> 1.
    let stale_err = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(StaleTakeoverHandler {
            database: fixture.database.clone(),
            takeover_dispatcher: Arc::clone(&takeover),
            failing: Some(failing),
            extra_advances: 0,
        }),
    );
    assert_eq!(
        stale_err
            .claim_and_dispatch_once()
            .await
            .expect("stale err"),
        1
    );
    let (fire_after_err, count_after_err) = read_cron_state(&fixture.database, &created.id).await;
    assert_eq!(
        count_after_err, 1,
        "stale failure must not rewind fired_count"
    );
    assert!(
        fire_after_err > af_core::clock::now(),
        "stale failure must not rewind fire_at to due"
    );

    // Case 2: Stale success must NOT overwrite newer progress after replica B advances 1 -> 3.
    sqlx::query(
        "UPDATE thread.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1",
    )
    .bind(&created.id)
    .execute(&mut *fixture.database.acquire().await.expect("db conn"))
    .await
    .expect("make due for stale ok test");
    let stale_ok = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(StaleTakeoverHandler {
            database: fixture.database.clone(),
            takeover_dispatcher: takeover,
            failing: None,
            extra_advances: 1,
        }),
    );
    assert_eq!(
        stale_ok.claim_and_dispatch_once().await.expect("stale ok"),
        1
    );
    let (fire_after_ok, count_after_ok) = read_cron_state(&fixture.database, &created.id).await;
    assert_eq!(
        count_after_ok, 3,
        "stale completion must not rewind fired_count from 3 to 2"
    );
    assert!(
        fire_after_ok > af_core::clock::now(),
        "stale completion must preserve replica B's scheduled fire_at"
    );

    fixture.cleanup().await;
}

#[derive(Debug)]
struct RecordingHandler(Arc<tokio::sync::Mutex<Vec<TimerType>>>);

#[async_trait::async_trait]
impl afd_cron::TimerHandler for RecordingHandler {
    async fn handle_one_shot(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.0.lock().await.push(timer.timer_type);
        Ok(afd_cron::TimerOutcome::Fired)
    }
    async fn handle_cron(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.0.lock().await.push(timer.timer_type);
        Ok(afd_cron::TimerOutcome::Fired)
    }
    async fn handle_system(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        self.0.lock().await.push(timer.timer_type);
        Ok(afd_cron::TimerOutcome::Fired)
    }
}

#[tokio::test]
async fn integration_schedule_mutations_emit_tracing_events() {
    let capture = af_core::test_util::trace::Capture::install();
    let fixture = TimerFixture::seed().await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let schedules = Schedules::new(fixture.database.clone(), Entropy::new()).with_bus(bus);
    let created = schedules
        .create(
            &fixture.workspace,
            NewSchedule {
                fleet: &fixture.fleet,
                source: Source::Fleet,
                cron: "* * * * *",
                timezone: "UTC",
                message: "span check",
                once: false,
                exact_timing: true,
                max_iterations: None,
                daemon: false,
            },
            af_core::clock::now(),
        )
        .await
        .expect("create schedule")
        .expect("accepted");
    assert!(
        schedules
            .delete_in_workspace(&fixture.workspace, &fixture.fleet, &created.schedule_id)
            .await
            .expect("delete schedule")
    );
    let actions: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("schedule_mutated"))
        .filter_map(|event| event.field("action").map(str::to_owned))
        .collect();
    assert!(
        actions.iter().any(|a| a == "created") && actions.iter().any(|a| a == "deleted"),
        "expected schedule_mutated created & deleted events, got {actions:?}"
    );
    fixture.cleanup().await;
}

/// Every timer writer (`OneShot`, on-demand `LeaseReaper`, on-demand `ApprovalSweep`,
/// `Schedules::create` with `schedule_mutated` tracing event) wakes the zero-idle-poll
/// dispatcher in < 200ms without a 30s cap and returns to idle (`None`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_cron_timers_every_writer_wakes_immediately() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
    let bus = afd_bus::test_util::lane().await.expect("lane bus");
    let wake = bus
        .subscribe(&afd_bus::Subject::TimersWake)
        .await
        .expect("subscribe timers wake");

    sqlx::query("UPDATE thread.timers SET cancelled_at = now() WHERE cancelled_at IS NULL AND fired_at IS NULL")
        .execute(&mut *fixture.database.acquire().await.expect("clear timers"))
        .await
        .expect("clear leftover timers");

    let fired_types = Arc::new(tokio::sync::Mutex::new(Vec::<TimerType>::new()));
    let token = CancellationToken::new();
    let dispatcher = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(RecordingHandler(Arc::clone(&fired_types))),
    )
    .with_bus(bus.clone())
    .with_wake_debounce(Duration::ZERO);
    let runner = tokio::spawn(dispatcher.run(Some(wake), token.clone()));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        afd_cron::timer::claim::next_due_delay(&fixture.database)
            .await
            .expect("idle next_due_delay"),
        None
    );

    let store = TimerStore::new(fixture.database.clone(), bus.clone(), Entropy::new());
    let started = std::time::Instant::now();
    store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt: "immediate oneshot",
            fire_at: af_core::clock::now(),
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: true,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("create oneshot");
    wait_for_timer(&fired_types, TimerType::OneShot, started).await;

    for kind in [TimerType::LeaseReaper, TimerType::ApprovalSweep] {
        let t0 = std::time::Instant::now();
        store
            .ensure_system_timer(kind, af_core::clock::now())
            .await
            .expect("arm on-demand system timer");
        wait_for_timer(&fired_types, kind, t0).await;
    }

    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        afd_cron::timer::claim::next_due_delay(&fixture.database)
            .await
            .expect("post-system next_due_delay"),
        None,
        "on-demand LeaseReaper and ApprovalSweep must not self-reschedule into an idle loop"
    );

    token.cancel();
    runner.await.expect("dispatcher stops cleanly");
    fixture.cleanup().await;
}

async fn wait_for_timer(
    fired: &Arc<tokio::sync::Mutex<Vec<TimerType>>>,
    expected: TimerType,
    started: std::time::Instant,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !fired.lock().await.contains(&expected) {
        assert!(
            std::time::Instant::now() < deadline,
            "{expected:?} did not fire promptly"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "{expected:?} wake exceeded 200ms: {:?}",
        started.elapsed()
    );
}
