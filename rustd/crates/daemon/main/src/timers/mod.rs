//! Multi-replica PostgreSQL timer dispatcher supervised by `agentsfleetd`.

use std::sync::Arc;
use std::time::Duration;

use af_core::error_code::{Coded as _, Logged};
use af_crypto::entropy::Entropy;
use afd_cron::{
    ClaimedTimer, TimerDispatcher, TimerHandler, TimerOutcome, TimerStore, TimerType,
    TurnTimerHandler,
};
use afd_db::Db;
use afd_fleet::durable_task::{DurableTasks, head_refresh_retry_delay};
use afd_fleet::run::Runs;
use afd_gateway::Gateway;
use afd_runner::Runners;
use afd_turns::Turns;
use async_trait::async_trait;

use crate::plane::ServingPlane;
use crate::supervisor::Supervisor;

mod expiry;

use self::expiry::{ExpiryProbe, earliest_run_expiry};

/// Supervised task name for the PostgreSQL timer dispatcher.
pub const TIMER_DISPATCHER: &str = "cron:timers";

/// Retry backoff when a system timer sweep or expiry probe fails transiently.
const SYSTEM_RETRY_BACKOFF: Duration = Duration::from_secs(2);
/// Minimum floor between consecutive system timer sweeps so contended lanes never spin at 0ms.
const SYSTEM_REARM_FLOOR: Duration = Duration::from_secs(1);

/// Composite daemon timer handler routing `one_shot`/`cron` to turn admission and
/// internal system timers to their domain owners.
#[derive(Debug)]
struct DaemonTimerHandler {
    turns: TurnTimerHandler,
    runners: Runners,
    runs: Runs,
    durable_tasks: DurableTasks,
    gateway: Gateway,
    bus: afd_bus::Handle,
}

fn next_system_outcome(
    now: jiff::Timestamp,
    next_expiry: Option<jiff::Timestamp>,
    had_error: bool,
) -> TimerOutcome {
    let retry_at = af_core::clock::after(now, SYSTEM_RETRY_BACKOFF);
    match next_expiry {
        Some(expiry) => {
            let bounded = expiry.max(af_core::clock::after(now, SYSTEM_REARM_FLOOR));
            TimerOutcome::RescheduleAt(if had_error {
                bounded.min(retry_at)
            } else {
                bounded
            })
        }
        None if had_error => TimerOutcome::RescheduleAt(retry_at),
        None => TimerOutcome::Fired,
    }
}

fn warn_timer_err(event: &'static str, error: &impl af_core::error_code::Coded) {
    let Logged { error_code, reason } = error.logged();
    tracing::warn!(event, error_code, reason);
}

#[async_trait]
impl TimerHandler for DaemonTimerHandler {
    async fn handle_one_shot(&self, timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        self.turns.handle_one_shot(timer).await
    }

    async fn handle_cron(&self, timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        self.turns.handle_cron(timer).await
    }

    async fn handle_system(&self, timer: &ClaimedTimer) -> afd_cron::Result<TimerOutcome> {
        match timer.timer_type {
            TimerType::ExpiryReaper => Ok(self.handle_expiry_reaper().await),
            TimerType::WaitRecheck => match self.durable_tasks.recheck_wait(timer).await {
                Ok(outcome) => Ok(outcome),
                Err(error) => {
                    warn_timer_err("timer_wait_recheck_failed", &error);
                    let delay = afd_fleet::durable_task::wait_recheck_delay(timer.fired_count);
                    Ok(TimerOutcome::RescheduleAt(af_core::clock::after(
                        af_core::clock::now(),
                        delay,
                    )))
                }
            },
            TimerType::HeadRefreshRetry => {
                match self.durable_tasks.handle_head_refresh_retry(timer).await {
                    Ok(outcome) => Ok(outcome),
                    Err(error) => {
                        warn_timer_err("timer_head_refresh_retry_failed", &error);
                        let delay = head_refresh_retry_delay(timer.fired_count.saturating_sub(1));
                        Ok(TimerOutcome::RescheduleAt(af_core::clock::after(
                            af_core::clock::now(),
                            delay,
                        )))
                    }
                }
            }
            TimerType::OneShot | TimerType::Cron => Ok(TimerOutcome::Fired),
        }
    }
}

/// Starts [`TimerDispatcher`] under `supervisor`, subscribed to `af.timers.wake`,
/// and arms the on-demand expiry reaper only when active unsettled runs exist.
///
/// # Errors
/// Fails boot if the NATS wake subscription cannot open.
pub(crate) async fn spawn(
    supervisor: &mut Supervisor,
    database: &Db,
    bus: afd_bus::Handle,
    plane: &ServingPlane,
) -> afd_bus::Result<()> {
    let wake = bus.subscribe(&afd_bus::Subject::TimersWake).await?;
    let store = TimerStore::new(database.clone(), bus.clone(), Entropy::new());
    arm_initial_system_timers(supervisor, &store, plane).await;
    let turns = Turns::new(database.clone(), bus.clone(), Entropy::new());
    let handler = Arc::new(DaemonTimerHandler {
        turns: TurnTimerHandler::new(turns),
        runners: plane.runners().clone(),
        runs: plane.runs().runs.clone(),
        durable_tasks: plane.durable_tasks().clone(),
        gateway: plane.runner_streams().clone(),
        bus: bus.clone(),
    });
    let dispatcher = TimerDispatcher::new(database.clone(), handler).with_bus(bus);
    supervisor.spawn(TIMER_DISPATCHER, move |token| {
        dispatcher.run(Some(wake), token)
    });
    Ok(())
}

async fn arm_initial_system_timers(
    supervisor: &mut Supervisor,
    store: &TimerStore,
    plane: &ServingPlane,
) {
    arm_initial_expiry_reaper(supervisor, store, &plane.runs().runs).await;
}

async fn arm_initial_expiry_reaper(supervisor: &mut Supervisor, store: &TimerStore, runs: &Runs) {
    let retry_at = af_core::clock::after(af_core::clock::now(), SYSTEM_RETRY_BACKOFF);
    let expiry_target = match earliest_run_expiry(runs).await {
        ExpiryProbe::Next(next_expiry) => next_expiry,
        ExpiryProbe::Failed => Some(retry_at),
    };
    if let Some(at) = expiry_target {
        arm_or_retry_at_boot(
            supervisor,
            store,
            TimerType::ExpiryReaper,
            at,
            "cron:timers:boot-expiry-reaper",
        )
        .await;
    }
}

async fn arm_or_retry_at_boot(
    supervisor: &mut Supervisor,
    store: &TimerStore,
    kind: TimerType,
    target: jiff::Timestamp,
    task_name: &'static str,
) {
    let Err(error) = store.ensure_system_timer(kind, target).await else {
        return;
    };
    let timer_type = kind.as_str();
    let Logged { error_code, reason } = error.logged();
    let event = "timer_boot_arm_failed";
    tracing::warn!(event, timer_type, error_code, reason);
    let retry_store = store.clone();
    supervisor.spawn(task_name, async move |token| {
        let mut attempt: u64 = 0;
        loop {
            tokio::select! {
                biased;
                () = token.cancelled() => return,
                () = tokio::time::sleep(SYSTEM_RETRY_BACKOFF) => {}
            }
            attempt = attempt.saturating_add(1);
            let res = tokio::select! {
                biased;
                () = token.cancelled() => return,
                res = retry_store.ensure_system_timer(kind, target) => res,
            };
            match res {
                Ok(()) => {
                    let event = "timer_boot_arm_recovered";
                    tracing::info!(event, timer_type, attempt);
                    return;
                }
                Err(err) => {
                    let Logged { error_code, reason } = err.logged();
                    let event = "timer_boot_arm_retry_failed";
                    tracing::warn!(event, timer_type, attempt, error_code, reason);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod test_integration_expiry_reaper;

#[cfg(test)]
mod test_integration_timers;
