use std::sync::Arc;

use af_core::id::Uuid7;
use af_core::paging::Walk;
use af_crypto::entropy::Entropy;
use af_observability::test_util::Capture as MetricsCapture;
use afd_cron::{
    CancelCondition, NewSchedule, NewTimer, Schedules, Source, TimerDispatcher, TimerStore,
    TimerType, TurnTimerHandler,
};
use afd_db::test_util::mint_id;
use afd_turns::Turns;
use jiff::SignedDuration;

use super::{DISPATCHER_SERIAL, TimerFixture, read_timer_fired};

/// `max_iterations` halts recurring fires with `outcome = "exhausted"`, and
/// `daemon = false` crons cancel on task end while `daemon = true` crons survive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_bounded_and_task_scoped_crons_stop_cleanly() {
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
    let dispatcher = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(TurnTimerHandler::new(turns)),
    );
    verify_bounded_cron_exhaustion(&fixture, &store, &dispatcher, &metrics, before_exhausted).await;
    verify_task_scoped_cron_cancellation(&fixture, &store).await;
    fixture.cleanup().await;
}

async fn verify_bounded_cron_exhaustion(
    fixture: &TimerFixture,
    store: &TimerStore,
    dispatcher: &TimerDispatcher,
    metrics: &MetricsCapture,
    before_exhausted: u64,
) {
    let past = af_core::clock::now()
        .checked_sub(SignedDuration::from_secs(5))
        .expect("past instant");
    let bounded = create_cron(
        store,
        fixture,
        None,
        "bounded recurring check",
        past,
        Some(2),
        true,
    )
    .await;
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("fire 1"),
        1
    );
    backdate_timer(fixture, &bounded.id).await;
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("fire 2"),
        1
    );
    backdate_timer(fixture, &bounded.id).await;
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("fire 3"),
        0
    );
    assert_eq!(
        fixture.turn_count().await,
        2,
        "must never fire a third turn"
    );
    let (fired_at, fired_count) = read_timer_fired(&fixture.database, &bounded.id).await;
    assert!(fired_at.is_some(), "exhausted cron stamps fired_at");
    assert_eq!(fired_count, 2);
    let after_exhausted = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "cron"), ("outcome", "exhausted")],
    );
    assert_eq!(after_exhausted - before_exhausted, 1);
}

async fn backdate_timer(fixture: &TimerFixture, id: &Uuid7) {
    sqlx::query("UPDATE loops.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(&mut *fixture.database.acquire().await.expect("db conn"))
        .await
        .expect("backdate timer");
}

async fn create_cron(
    store: &TimerStore,
    fixture: &TimerFixture,
    durable_task_id: Option<&Uuid7>,
    prompt: &str,
    fire_at: jiff::Timestamp,
    max_iterations: Option<u32>,
    daemon: bool,
) -> afd_cron::Timer {
    store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id,
            timer_type: TimerType::Cron,
            prompt,
            fire_at,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: Some("*/5 * * * *"),
            timezone: Some("UTC"),
            exact_timing: max_iterations.is_some(),
            max_iterations,
            daemon,
            created_by_run_id: None,
        })
        .await
        .expect("create cron")
}

async fn seed_durable_task_for_timer_test(fixture: &TimerFixture) -> Uuid7 {
    let (task_id, item_id, turn_id, binding_key) = (mint_id(), mint_id(), mint_id(), mint_id());
    let mut conn = fixture.database.acquire().await.expect("db conn");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("begin durable task seed tx");
    sqlx::query("SET CONSTRAINTS ALL DEFERRED")
        .execute(&mut *tx)
        .await
        .expect("defer mutual durable task constraints");
    insert_task_item_and_thread(&mut tx, fixture, &task_id, &item_id, &turn_id, &binding_key).await;
    sqlx::query(
        "INSERT INTO fleet.tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, \
          title, objective, questions, goal_hash, target, status, \
          resource_version, generation, stop_generation, input_sequence, covered_input_sequence, \
          commit_sequence, confirmed_commit_sequence, used_model_nanos, \
          used_running_nanos, used_runs, used_commits, used_decision_calls, \
          created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'task scoped timer test', 'verify daemon=false cancellation', \
                 '[]'::jsonb, 'digest', '{}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, now(), now())",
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

async fn insert_task_item_and_thread(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    fixture: &TimerFixture,
    task_id: &Uuid7,
    item_id: &Uuid7,
    turn_id: &Uuid7,
    binding_key: &Uuid7,
) {
    sqlx::query(
        "INSERT INTO fleet.task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, \
          binding_digest, action, durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 0, 'digest', 'create', $6, now(), now())",
    )
    .bind(item_id)
    .bind(&fixture.fleet)
    .bind(&fixture.workspace)
    .bind(turn_id)
    .bind(binding_key)
    .bind(task_id)
    .execute(&mut **tx)
    .await
    .expect("seed durable task item");
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, NULL, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(task_id)
    .bind(&fixture.fleet)
    .bind(&fixture.workspace)
    .bind(&fixture.tenant)
    .execute(&mut **tx)
    .await
    .expect("seed durable task thread");
}

async fn verify_task_scoped_cron_cancellation(fixture: &TimerFixture, store: &TimerStore) {
    let task_id = seed_durable_task_for_timer_test(fixture).await;
    let future = af_core::clock::now()
        .checked_add(SignedDuration::from_secs(300))
        .expect("future instant");
    let task_scoped = create_cron(
        store,
        fixture,
        Some(&task_id),
        "task-scoped cron",
        future,
        None,
        false,
    )
    .await;
    let persistent = create_cron(
        store,
        fixture,
        Some(&task_id),
        "daemon cron",
        future,
        None,
        true,
    )
    .await;

    let mut conn = fixture.database.acquire().await.expect("db conn");
    let cancelled = TimerStore::cancel_for_task(&mut conn, &task_id)
        .await
        .expect("cancel task-scoped timers");
    assert_eq!(
        cancelled, 1,
        "only daemon = false timer cancels on task end"
    );
    let scoped_cancelled: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT cancelled_at FROM loops.timers WHERE id = $1")
            .bind(&task_scoped.id)
            .fetch_one(&mut *conn)
            .await
            .expect("read task-scoped timer");
    let daemon_cancelled: Option<jiff_sqlx::Timestamp> =
        sqlx::query_scalar("SELECT cancelled_at FROM loops.timers WHERE id = $1")
            .bind(&persistent.id)
            .fetch_one(&mut *conn)
            .await
            .expect("read daemon timer");
    assert!(scoped_cancelled.is_some(), "task-scoped cron cancelled");
    assert!(daemon_cancelled.is_none(), "daemon cron stays live");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_once_schedule_timer_emits_schedule_fire_and_retires_row() {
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

    sqlx::query(
        "UPDATE loops.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE schedule_id = $1",
    )
    .bind(&created.schedule_id)
    .execute(&mut *fixture.database.acquire().await.expect("db conn"))
    .await
    .expect("backdate once schedule timer");

    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let dispatcher = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(TurnTimerHandler::new(turns)),
    );
    assert_eq!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("fire once"),
        1
    );
    assert_once_schedule_inbox(&fixture, &created.schedule_id).await;
    fixture.cleanup().await;
}

async fn assert_once_schedule_inbox(fixture: &TimerFixture, schedule_id: &Uuid7) {
    let (producer, producer_key, body): (String, String, serde_json::Value) = sqlx::query_as(
        "SELECT producer, producer_key, request_json FROM loops.active_turns WHERE fleet_id = $1",
    )
    .bind(&fixture.fleet)
    .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
    .await
    .expect("read admitted schedule turn");
    assert_eq!(producer, afd_turns::Producer::ScheduleFire.as_str());
    assert_eq!(
        producer_key,
        format!("{}:{}:once", fixture.fleet.as_str(), schedule_id.as_str())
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
        Some(schedule_id.as_str())
    );
    assert!(
        schedule_obj
            .get("description")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|d| !d.is_empty())
    );
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM fleet.schedules WHERE id = $1")
        .bind(schedule_id)
        .fetch_one(&mut *fixture.database.acquire().await.expect("db conn"))
        .await
        .expect("count remaining schedules");
    assert_eq!(remaining, 0, "once schedule retired after firing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_max_iterations_fleet_schedule_retires_when_exhausted() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let schedules = Schedules::new(fixture.database.clone(), Entropy::new()).with_bus(bus.clone());
    let created = schedules
        .create(
            &fixture.workspace,
            NewSchedule {
                fleet: &fixture.fleet,
                source: Source::Fleet,
                cron: "* * * * *",
                timezone: "UTC",
                message: "single capped fleet wake",
                once: false,
                exact_timing: true,
                max_iterations: Some(1),
                daemon: false,
            },
            af_core::clock::now(),
        )
        .await
        .expect("create capped fleet schedule")
        .expect("accepted");
    sqlx::query(
        "UPDATE loops.timers SET fire_at = statement_timestamp() - interval '1 second' \
         WHERE schedule_id = $1 AND fired_at IS NULL",
    )
    .bind(&created.schedule_id)
    .execute(&mut *fixture.database.acquire().await.expect("db conn"))
    .await
    .expect("backdate capped fleet schedule timer");

    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let dispatcher = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(TurnTimerHandler::new(turns)),
    );
    assert_eq!(
        dispatcher
            .claim_and_dispatch_once()
            .await
            .expect("fire capped schedule once"),
        1
    );
    let listed = schedules
        .list(&fixture.workspace, &fixture.fleet, &Walk::first(50))
        .await
        .expect("list fleet schedules");
    assert!(
        listed.rows.is_empty(),
        "exhausted max_iterations=1 schedule must retire instead of remaining scheduled: {listed:?}"
    );
    fixture.cleanup().await;
}
