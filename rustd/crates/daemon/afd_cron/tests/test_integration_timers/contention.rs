use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_observability::test_util::Capture as MetricsCapture;
use afd_cron::{TimerDispatcher, TimerStore, TurnTimerHandler};
use afd_turns::Turns;
use jiff::SignedDuration;
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;

use super::{DISPATCHER_SERIAL, TimerFixture, create_oneshot, read_timer_fired};

const CONTENTION_CALLERS: usize = 100;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_one_shot_timer_fires_once_under_contention() {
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
    let created = create_oneshot(&store, &fixture, "wake up under 100-way contention", past).await;
    let turns = Turns::for_tests(fixture.database.clone(), bus);
    let dispatcher = Arc::new(TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(TurnTimerHandler::new(turns)),
    ));
    assert_eq!(race_contention_callers(&dispatcher).await, 1);
    assert_eq!(fixture.turn_count().await, 1);
    let (fired_at, fired_count) = read_timer_fired(&fixture.database, &created.id).await;
    assert!(fired_at.is_some(), "fired_at stamped once");
    assert_eq!(fired_count, 1, "fired_count incremented once");
    assert_contention_metrics(&metrics, before_fired, before_lag);
    fixture.cleanup().await;
}

async fn race_contention_callers(dispatcher: &Arc<TimerDispatcher>) -> usize {
    let barrier = Arc::new(Barrier::new(CONTENTION_CALLERS));
    let mut tasks = Vec::with_capacity(CONTENTION_CALLERS);
    for _ in 0..CONTENTION_CALLERS {
        let barrier = Arc::clone(&barrier);
        let dispatcher = Arc::clone(dispatcher);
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
    total_claimed
}

fn assert_contention_metrics(metrics: &MetricsCapture, before_fired: u64, before_lag: u64) {
    let after_fired = metrics.sum(
        "agentsfleet_timers_fired_total",
        &[("timer_type", "one_shot"), ("outcome", "fired")],
    );
    let after_lag = metrics.histogram_count(
        "agentsfleet_timers_fire_lag_seconds",
        &[("timer_type", "one_shot"), ("exact_timing", "false")],
    );
    assert_eq!(after_fired - before_fired, 1);
    assert_eq!(after_lag - before_lag, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_timer_dispatcher_recovers_when_nats_wake_is_dropped() {
    let _serial = DISPATCHER_SERIAL.lock().await;
    let fixture = TimerFixture::seed().await;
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
    let token = CancellationToken::new();
    let dispatcher = TimerDispatcher::new(
        fixture.database.clone(),
        Arc::new(TurnTimerHandler::new(turns)),
    )
    .with_bus(bus)
    .with_wake_debounce(Duration::ZERO);
    let runner = tokio::spawn(dispatcher.run(Some(wake), token.clone()));

    let soon = af_core::clock::now()
        .checked_add(SignedDuration::from_millis(80))
        .expect("soon instant");
    let created = create_oneshot(&store, &fixture, "recover without nats wake", soon).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    server.gap(&afd_bus::Subject::TimersWake);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while fixture.turn_count().await == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "dispatcher must fire on gap"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    token.cancel();
    runner.await.expect("dispatcher stops cleanly");
    let (fired_at, _) = read_timer_fired(&fixture.database, &created.id).await;
    assert!(fired_at.is_some(), "timer fired after gap recovery");
    assert_eq!(fixture.turn_count().await, 1);
    fixture.cleanup().await;
}
