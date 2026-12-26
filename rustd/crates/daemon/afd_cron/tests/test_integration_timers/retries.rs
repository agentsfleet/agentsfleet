use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_cron::{
    CancelCondition, NewTimer, TimerDispatcher, TimerStore, TimerType, TurnTimerHandler,
};
use afd_db::Db;
use afd_turns::Turns;
use jiff::{SignedDuration, Timestamp};

use super::{DISPATCHER_SERIAL, TimerFixture, create_oneshot, read_timer_fired};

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

fn fail_once_dispatcher(database: &Db, bus: afd_bus::Handle) -> TimerDispatcher {
    let failing = TurnTimerHandler::new(Turns::for_tests(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
    ));
    let inner = TurnTimerHandler::new(Turns::for_tests(database.clone(), bus));
    let handler = Arc::new(FailOnceHandler {
        attempts: std::sync::atomic::AtomicUsize::new(0),
        failing,
        inner,
    });
    TimerDispatcher::new(database.clone(), handler)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_one_shot_timer_retries_after_transient_handler_error() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
    let (bus, _server) = afd_bus::test_util::detached().expect("in-process bus");
    let store = TimerStore::new(fixture.database.clone(), bus.clone(), Entropy::new());
    let past = af_core::clock::now()
        .checked_sub(SignedDuration::from_secs(2))
        .expect("past instant");
    let created = create_oneshot(&store, &fixture, "must survive transient error", past).await;
    let dispatcher = fail_once_dispatcher(&fixture.database, bus);

    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("try 1"),
        1
    );
    let (fired_err, count_err) = read_timer_fired(&fixture.database, &created.id).await;
    assert!(fired_err.is_none() && count_err == 0);
    assert_eq!(fixture.turn_count().await, 0);

    // Retry backoff prevents immediate 0ms spin-loops; after 1s the retry succeeds.
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("backoff"),
        0
    );
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert_eq!(
        dispatcher.claim_and_dispatch_once().await.expect("retry"),
        1
    );
    let (fired_ok, count_ok) = read_timer_fired(&fixture.database, &created.id).await;
    assert!(fired_ok.is_some() && count_ok == 1);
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
        _: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        Ok(afd_cron::TimerOutcome::Fired)
    }

    async fn handle_cron(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        for _ in 0..=self.extra_advances {
            sqlx::query(
                "UPDATE loops.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1",
            )
            .bind(&timer.id)
            .execute(&mut *self.database.acquire().await.expect("db conn"))
            .await
            .expect("expire heartbeat for takeover");
            assert_eq!(
                self.takeover_dispatcher
                    .claim_and_dispatch_once()
                    .await
                    .expect("takeover"),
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
        _: &afd_cron::ClaimedTimer,
    ) -> afd_cron::Result<afd_cron::TimerOutcome> {
        Ok(afd_cron::TimerOutcome::Fired)
    }
}

async fn read_cron_state(database: &Db, id: &Uuid7) -> (Timestamp, i32) {
    let (fire_at, count): (jiff_sqlx::Timestamp, i32) =
        sqlx::query_as("SELECT fire_at, fired_count FROM loops.timers WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *database.acquire().await.expect("db conn"))
            .await
            .expect("read cron state");
    (fire_at.to_jiff(), count)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_stale_cron_claim_cannot_overwrite_newer_progress() {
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
    assert_stale_error_preserves_progress(&fixture.database, &created.id, &takeover, failing).await;
    assert_stale_ok_preserves_progress(&fixture.database, &created.id, takeover).await;
    fixture.cleanup().await;
}

async fn assert_stale_error_preserves_progress(
    database: &Db,
    timer_id: &Uuid7,
    takeover: &Arc<TimerDispatcher>,
    failing: TurnTimerHandler,
) {
    let stale_err = TimerDispatcher::new(
        database.clone(),
        Arc::new(StaleTakeoverHandler {
            database: database.clone(),
            takeover_dispatcher: Arc::clone(takeover),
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
    let (fire_after_err, count_after_err) = read_cron_state(database, timer_id).await;
    assert_eq!(
        count_after_err, 1,
        "stale failure must not rewind fired_count"
    );
    assert!(
        fire_after_err > af_core::clock::now(),
        "stale failure must not rewind fire_at"
    );
}

async fn assert_stale_ok_preserves_progress(
    database: &Db,
    timer_id: &Uuid7,
    takeover: Arc<TimerDispatcher>,
) {
    sqlx::query("UPDATE loops.timers SET fire_at = statement_timestamp() - interval '1 second' WHERE id = $1")
        .bind(timer_id)
        .execute(&mut *database.acquire().await.expect("db conn"))
        .await
        .expect("make due for stale ok test");
    let stale_ok = TimerDispatcher::new(
        database.clone(),
        Arc::new(StaleTakeoverHandler {
            database: database.clone(),
            takeover_dispatcher: takeover,
            failing: None,
            extra_advances: 1,
        }),
    );
    assert_eq!(
        stale_ok.claim_and_dispatch_once().await.expect("stale ok"),
        1
    );
    let (fire_after_ok, count_after_ok) = read_cron_state(database, timer_id).await;
    assert_eq!(
        count_after_ok, 3,
        "stale completion must not rewind fired_count"
    );
    assert!(
        fire_after_ok > af_core::clock::now(),
        "stale completion must preserve fire_at"
    );
}
