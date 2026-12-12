//! Unit tests for `TimerDispatcher::fire_lag` and claim finalization failure logging.
#![expect(
    clippy::expect_used,
    reason = "test module: unmet assertions fail loudly"
)]

use std::time::Duration;

use af_core::{clock, id::Uuid7};

use super::{ClaimedTimer, TimerType, fire_lag};

#[test]
fn fire_lag_clamps_early_claim_to_zero() {
    let now = clock::now();
    let id =
        Uuid7::parse("019f0000-0000-7000-8000-000000000001").unwrap_or_else(|_| unreachable!());
    let timer = ClaimedTimer {
        id,
        workspace_id: None,
        fleet_id: None,
        thread_id: None,
        schedule_id: None,
        durable_task_id: None,
        timer_type: TimerType::OneShot,
        prompt: String::new(),
        fire_at: clock::after(now, Duration::from_secs(5)),
        claimed_at: now,
        exact_timing: true,
        max_iterations: None,
        fired_count: 1,
        daemon: false,
        exhausted: false,
    };
    assert_eq!(fire_lag(&timer), Duration::ZERO);
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn dispatch_one_logs_claim_finalization_failures_across_all_outcomes() {
    use std::sync::Arc;

    use af_core::test_util::trace::Capture;
    use async_trait::async_trait;

    use super::super::claim::{ClaimCompletion, PendingClaim};
    use super::{TimerDispatcher, TimerHandler, TimerOutcome};
    use crate::error::{Error, Result};

    #[derive(Debug)]
    struct FixedHandler(u8);
    #[async_trait]
    impl TimerHandler for FixedHandler {
        async fn handle_one_shot(&self, _: &ClaimedTimer) -> Result<TimerOutcome> {
            match self.0 {
                0 => Ok(TimerOutcome::CancelledRace),
                1 => Ok(TimerOutcome::Fired),
                _ => Err(Error::from(serde_json::Error::io(std::io::Error::other(
                    "injected dispatch error",
                )))),
            }
        }
        async fn handle_cron(&self, _: &ClaimedTimer) -> Result<TimerOutcome> {
            Ok(TimerOutcome::Fired)
        }
        async fn handle_system(&self, _: &ClaimedTimer) -> Result<TimerOutcome> {
            Ok(TimerOutcome::Fired)
        }
    }

    let _capture = Capture::install();
    let now = clock::now();
    let id =
        Uuid7::parse("019f0000-0000-7000-8000-000000000002").unwrap_or_else(|_| unreachable!());
    let db = afd_db::test_util::unreachable_db();
    for (mode, completion) in [
        (
            0_u8,
            ClaimCompletion::StampFired {
                claimed_fire_at: now,
            },
        ),
        (
            1,
            ClaimCompletion::StampFired {
                claimed_fire_at: now,
            },
        ),
        (
            2,
            ClaimCompletion::StampFired {
                claimed_fire_at: now,
            },
        ),
        (2, ClaimCompletion::AlreadyFinalized),
    ] {
        let dispatcher = TimerDispatcher::new(db.clone(), Arc::new(FixedHandler(mode)));
        let pending = PendingClaim {
            timer: ClaimedTimer {
                id: id.clone(),
                workspace_id: None,
                fleet_id: None,
                thread_id: None,
                schedule_id: None,
                durable_task_id: None,
                timer_type: TimerType::OneShot,
                prompt: String::new(),
                fire_at: now,
                claimed_at: now,
                exact_timing: true,
                max_iterations: None,
                fired_count: 1,
                daemon: false,
                exhausted: false,
            },
            prior_count: 0,
            completion,
        };
        dispatcher.dispatch_one(&pending).await;
    }
}

#[test]
fn timer_row_rejects_unknown_cancel_condition_and_negative_max_iterations() {
    use jiff_sqlx::ToSqlx as _;

    use super::super::model::{Timer, TimerRow};

    let now = clock::now().to_sqlx();
    let id =
        Uuid7::parse("019f0000-0000-7000-8000-000000000003").unwrap_or_else(|_| unreachable!());
    let make = |cancel: &str, max_iterations: Option<i32>| TimerRow {
        id: id.clone(),
        workspace_id: None,
        fleet_id: None,
        thread_id: None,
        schedule_id: None,
        durable_task_id: None,
        timer_type: "one_shot".to_owned(),
        prompt: String::new(),
        fire_at: now,
        cancel_condition: cancel.to_owned(),
        cancel_sender_id: None,
        cron_expression: None,
        timezone: None,
        exact_timing: true,
        max_iterations,
        fired_count: 0,
        daemon: false,
        created_by_run_id: None,
        cancelled_at: None,
        fired_at: None,
        created_at: now,
        updated_at: now,
    };
    let _bad_cancel = Timer::try_from(make("bogus", None)).expect_err("bogus cancel rejected");
    let _bad_max = Timer::try_from(make("never", Some(-1))).expect_err("negative max rejected");
}
