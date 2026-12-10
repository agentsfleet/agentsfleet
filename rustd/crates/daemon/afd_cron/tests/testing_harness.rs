//! Unit proofs for `afd_cron::testing` deterministic fake clock, fake scheduler,
//! and fake liveness monitor (zero external containers, zero wall-clock sleeps).

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: unmet preconditions fail loudly"
)]

use std::time::Duration;

use af_core::id::Uuid7;
use afd_cron::testing::{
    FakeClock, FakeLivenessMonitor, FakeScheduler, LivenessEvent, RetryDecision,
};
use afd_cron::{CancelCondition, TimerOutcome};
use jiff::Timestamp;

fn id(hex_tail: &str) -> Uuid7 {
    Uuid7::parse(&format!("0195b4ba-8d3a-7f13-8abc-{hex_tail}")).expect("canonical UUIDv7")
}

#[test]
fn fake_scheduler_drives_one_shot_early_cancel_bounded_cron_and_downtime_skip() {
    let start = Timestamp::constant(1_773_565_200, 0); // 2026-03-15T09:00:00Z
    let clock = FakeClock::new(start);
    let mut scheduler = FakeScheduler::new(clock.clone());

    let thread = id("000000000001");
    let sender = id("000000000002");
    let t_any = id("000000000010");
    let t_sender = id("000000000011");
    let t_never = id("000000000012");
    scheduler.arm_one_shot(
        t_any,
        Some(thread.clone()),
        Duration::from_secs(60),
        "any",
        CancelCondition::Any,
        None,
    );
    scheduler.arm_one_shot(
        t_sender,
        Some(thread.clone()),
        Duration::from_secs(60),
        "sender",
        CancelCondition::Sender,
        Some(sender.clone()),
    );
    scheduler.arm_one_shot(
        t_never.clone(),
        Some(thread.clone()),
        Duration::from_secs(60),
        "never",
        CancelCondition::Never,
        None,
    );

    assert_eq!(
        scheduler.cancel_matching_on_message(&thread, Some(&sender)),
        2
    );
    assert!(clock.advance(Duration::from_secs(60)) > start);
    let fired = scheduler.tick();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired.first().map(|f| &f.id), Some(&t_never));

    verify_bounded_and_task_scoped_crons(&clock, &mut scheduler);
}

fn verify_bounded_and_task_scoped_crons(clock: &FakeClock, scheduler: &mut FakeScheduler) {
    // Bounded cron (`max_iterations = 2`) with downtime jump fires once per tick and exhausts at 2.
    let task = id("000000000020");
    let cron_bounded = id("000000000021");
    let cron_task_scoped = id("000000000022");
    let cron_daemon = id("000000000023");
    let first = scheduler
        .arm_cron(
            cron_bounded.clone(),
            None,
            "*/5 * * * *",
            "UTC",
            "bounded",
            true,
            Some(2),
            true,
        )
        .expect("cron arms");
    scheduler.arm_cron(
        cron_task_scoped.clone(),
        Some(task.clone()),
        "*/5 * * * *",
        "UTC",
        "task-scoped",
        false,
        None,
        false,
    );
    scheduler.arm_cron(
        cron_daemon.clone(),
        Some(task.clone()),
        "*/5 * * * *",
        "UTC",
        "daemon",
        false,
        None,
        true,
    );

    assert_eq!(scheduler.cancel_for_task(&task), 1);
    assert!(
        scheduler
            .get(&cron_task_scoped)
            .expect("entry")
            .cancelled_at
            .is_some()
    );
    assert!(
        scheduler
            .get(&cron_daemon)
            .expect("entry")
            .cancelled_at
            .is_none()
    );

    // Jump 3 hours past first fire: single fire (no catch-up storm).
    clock.set(first);
    assert!(clock.advance(Duration::from_hours(3)) > first);
    let batch1 = scheduler.tick();
    assert!(
        batch1
            .iter()
            .any(|f| f.id == cron_bounded && f.outcome == TimerOutcome::Fired)
    );

    // Advance past second boundary -> exhausts at iteration 2.
    assert!(clock.advance(Duration::from_mins(10)) > first);
    let batch2 = scheduler.tick();
    assert!(
        batch2
            .iter()
            .any(|f| f.id == cron_bounded && f.outcome == TimerOutcome::Exhausted)
    );

    // Third interval: bounded cron never fires again.
    assert!(clock.advance(Duration::from_mins(10)) > first);
    let batch3 = scheduler.tick();
    assert!(!batch3.iter().any(|f| f.id == cron_bounded));
    verify_scheduler_edge_accessors(clock, scheduler);
}

fn verify_scheduler_edge_accessors(clock: &FakeClock, scheduler: &mut FakeScheduler) {
    assert_eq!(scheduler.clock().now(), clock.now());
    assert_ne!(scheduler.history(), []);

    // Cancelling on an unrelated thread skips already-fired/other-thread entries cleanly.
    let other_thread = id("000000000099");
    assert_eq!(scheduler.cancel_matching_on_message(&other_thread, None), 0);

    // Cron whose next fire cannot exist (Feb 30) returns None when armed.
    assert!(
        scheduler
            .arm_cron(
                id("000000000098"),
                None,
                "0 0 30 2 *",
                "UTC",
                "impossible",
                true,
                None,
                false,
            )
            .is_none()
    );
}

#[test]
fn fake_liveness_monitor_skips_reap_when_unarmed_and_ignores_unknown_runner_supersede() {
    let start = Timestamp::constant(1_773_565_200, 0);
    let clock = FakeClock::new(start);
    let mut monitor = FakeLivenessMonitor::new(clock);
    assert_eq!(monitor.reap_due(), [] as [Uuid7; 0]);
    monitor.supersede_runner(&id("000000000099"));
    monitor.drain_replica();
    assert!(!monitor.reaper_armed());
}

#[test]
fn fake_liveness_monitor_tracks_min_expiry_supersede_drain_silence_and_backoff() {
    let start = Timestamp::constant(1_773_565_200, 0);
    let clock = FakeClock::new(start);
    let mut monitor = FakeLivenessMonitor::new(clock.clone());

    let runner = id("000000000030");
    let fleet = id("000000000031");
    let short_run = id("000000000032");
    let long_run = id("000000000033");

    let short_exp = Timestamp::constant(1_773_565_203, 0);
    let long_exp = Timestamp::constant(1_773_565_238, 0);
    monitor.register_lease(short_run.clone(), runner.clone(), fleet.clone(), short_exp);
    monitor.register_lease(long_run, runner.clone(), fleet.clone(), long_exp);
    assert_eq!(monitor.earliest_expiry(), Some(short_exp));

    monitor.supersede_runner(&runner);
    monitor.drain_replica();
    assert!(monitor.reaper_armed());

    assert!(clock.advance(Duration::from_secs(3)) >= short_exp);
    assert_eq!(monitor.reap_due(), vec![short_run]);
    assert!(monitor.reaper_armed());

    monitor.record_silence(std::slice::from_ref(&fleet));
    assert!(monitor.events().iter().any(|event| {
        matches!(event, LivenessEvent::ThreadWoken { fleet_id, .. } if fleet_id == &fleet)
    }));

    assert_eq!(
        monitor.head_refresh_backoff(0),
        RetryDecision::RetryAt {
            attempt: 1,
            delay: Duration::from_secs(2),
            fire_at: Timestamp::constant(1_773_565_205, 0),
        }
    );
    assert_eq!(
        monitor.head_refresh_backoff(4),
        RetryDecision::RetryAt {
            attempt: 5,
            delay: Duration::from_secs(32),
            fire_at: Timestamp::constant(1_773_565_235, 0),
        }
    );
    assert_eq!(monitor.head_refresh_backoff(5), RetryDecision::Blocked);
}
