//! Multi-replica PostgreSQL timer dispatcher supervised by `agentsfleetd`.

use std::sync::Arc;
use std::time::Duration;

use af_core::error_code::{Coded as _, Logged};
use af_crypto::entropy::Entropy;
use afd_approval::Inbox;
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

/// Supervised task name for the PostgreSQL timer dispatcher.
pub const TIMER_DISPATCHER: &str = "cron:timers";

/// Retry backoff when a system timer sweep or expiry probe fails transiently.
const SYSTEM_RETRY_BACKOFF: Duration = Duration::from_secs(2);
/// Minimum floor between consecutive system timer sweeps so contended lanes never spin at 0ms.
const SYSTEM_REARM_FLOOR: Duration = Duration::from_secs(1);
/// Maximum DB-error reschedules for one `head_refresh_retry` timer (~11m with 2s..=60s backoff).
const HEAD_REFRESH_DB_ERROR_MAX_RETRIES: u32 = 15;

/// Composite daemon timer handler routing `one_shot`/`cron` to turn admission and
/// internal system timers to their domain owners.
#[derive(Debug)]
struct DaemonTimerHandler {
    turns: TurnTimerHandler,
    runners: Runners,
    runs: Runs,
    durable_tasks: DurableTasks,
    approvals: Inbox,
    gateway: Gateway,
    bus: afd_bus::Handle,
}

impl DaemonTimerHandler {
    async fn handle_expiry_reaper(&self) -> TimerOutcome {
        let mut wake_fleets = std::collections::BTreeSet::new();
        let mut had_error = false;
        match self
            .runners
            .reap_expired_connections(afd_billing::RUN_NANOS_PER_SEC)
            .await
        {
            Ok(outcome) => {
                wake_fleets.extend(outcome.fleets);
            }
            Err(error) => {
                had_error = true;
                warn_timer_err("timer_connection_expiry_reaper_failed", &error);
            }
        }
        match self.runs.reap_expired_runs().await {
            Ok(fleets) => {
                wake_fleets.extend(fleets);
            }
            Err(error) => {
                had_error = true;
                warn_timer_err("timer_expiry_reaper_failed", &error);
            }
        }
        let wake_gateway = !wake_fleets.is_empty();
        for fleet_id in wake_fleets {
            afd_bus::wake::publish(&self.bus, fleet_id).await;
        }
        if wake_gateway {
            self.gateway.recheck();
        }
        let now = af_core::clock::now();
        match earliest_connection_expiry(&self.runners, &self.runs).await {
            ExpiryProbe::Next(next_expiry) => next_system_outcome(now, next_expiry, had_error),
            ExpiryProbe::Failed => {
                TimerOutcome::RescheduleAt(af_core::clock::after(now, SYSTEM_RETRY_BACKOFF))
            }
        }
    }

    async fn handle_approval_sweep(&self) -> TimerOutcome {
        let mut had_error = false;
        if let Err(error) = self.approvals.sweep_expired().await {
            had_error = true;
            warn_timer_err("timer_approval_sweep_failed", &error);
        }
        let now = af_core::clock::now();
        match self.approvals.next_expiring_gate().await {
            Ok(next_expiry) => next_system_outcome(now, next_expiry, had_error),
            Err(error) => {
                warn_timer_err("timer_approval_next_expiry_failed", &error);
                TimerOutcome::RescheduleAt(af_core::clock::after(now, SYSTEM_RETRY_BACKOFF))
            }
        }
    }

    async fn retry_or_exhaust_head_refresh(
        &self,
        timer: &ClaimedTimer,
        error: &(impl af_core::error_code::Coded + Sync),
    ) -> TimerOutcome {
        if timer.fired_count < HEAD_REFRESH_DB_ERROR_MAX_RETRIES {
            warn_timer_err("timer_head_refresh_retry_failed", error);
            let delay = head_refresh_retry_delay(timer.fired_count.saturating_sub(1));
            return TimerOutcome::RescheduleAt(af_core::clock::after(af_core::clock::now(), delay));
        }
        warn_timer_err("timer_head_refresh_retry_exhausted", error);
        if let Some(fleet_id) = timer.fleet_id.as_ref() {
            afd_bus::wake::publish(&self.bus, fleet_id.clone()).await;
        }
        TimerOutcome::Fired
    }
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

fn min_optional_timestamp(
    a: Option<jiff::Timestamp>,
    b: Option<jiff::Timestamp>,
) -> Option<jiff::Timestamp> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// Outcome of reading the earliest pending heartbeat/run expiry across runner and run tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpiryProbe {
    /// Successfully probed both tables; holds the earliest expiry if any exists.
    Next(Option<jiff::Timestamp>),
    /// One of the probe queries failed (already logged with its error code).
    Failed,
}

async fn earliest_connection_expiry(runners: &Runners, runs: &Runs) -> ExpiryProbe {
    let conn = match runners.next_connection_expiry().await {
        Ok(expiry) => expiry,
        Err(error) => {
            warn_timer_err("timer_connection_next_expiry_failed", &error);
            return ExpiryProbe::Failed;
        }
    };
    let run = match runs.next_reap_expiry().await {
        Ok(expiry) => expiry,
        Err(error) => {
            warn_timer_err("timer_run_next_expiry_failed", &error);
            return ExpiryProbe::Failed;
        }
    };
    ExpiryProbe::Next(min_optional_timestamp(conn, run))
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
            TimerType::ApprovalSweep => Ok(self.handle_approval_sweep().await),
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
                    Err(error) => Ok(self.retry_or_exhaust_head_refresh(timer, &error).await),
                }
            }
            TimerType::OneShot | TimerType::Cron => Ok(TimerOutcome::Fired),
        }
    }
}

/// Starts [`TimerDispatcher`] under `supervisor`, subscribed to `af.timers.wake`,
/// and arms on-demand system timers only when live heartbeats or pending gates exist.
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
        approvals: plane.approvals().clone(),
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
    let retry_at = af_core::clock::after(af_core::clock::now(), SYSTEM_RETRY_BACKOFF);
    let expiry_target = match earliest_connection_expiry(plane.runners(), &plane.runs().runs).await
    {
        ExpiryProbe::Next(next_expiry) => next_expiry,
        ExpiryProbe::Failed => Some(retry_at),
    };
    let approval_target = match plane.approvals().next_expiring_gate().await {
        Ok(next_expiry) => next_expiry,
        Err(error) => {
            warn_timer_err("timer_approval_next_expiry_failed", &error);
            Some(retry_at)
        }
    };
    let boot_arms = [
        (
            TimerType::ExpiryReaper,
            expiry_target,
            "cron:timers:boot-expiry-reaper",
        ),
        (
            TimerType::ApprovalSweep,
            approval_target,
            "cron:timers:boot-approval-sweep",
        ),
    ];
    for (timer_type, target, task_name) in boot_arms {
        if let Some(at) = target {
            arm_or_retry_at_boot(supervisor, store, timer_type, at, task_name).await;
        }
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
#[path = "timers_tests.rs"]
mod tests;
