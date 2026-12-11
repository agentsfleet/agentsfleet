//! Multi-replica PostgreSQL timer dispatcher supervised by `agentsfleetd`.

use std::sync::Arc;

use af_core::error_code::{Coded as _, Logged};
use af_crypto::entropy::Entropy;
use afd_approval::Inbox;
use afd_cron::{
    ClaimedTimer, TimerDispatcher, TimerHandler, TimerOutcome, TimerStore, TimerType,
    TurnTimerHandler,
};
use afd_db::Db;
use afd_fleet::durable_task::DurableTasks;
use afd_fleet::run::Runs;
use afd_gateway::Gateway;
use afd_runner::Runners;
use afd_turns::Turns;
use async_trait::async_trait;

use crate::plane::ServingPlane;
use crate::supervisor::Supervisor;

/// Supervised task name for the PostgreSQL timer dispatcher.
pub const TIMER_DISPATCHER: &str = "cron:timers";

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
    timer_store: TimerStore,
    bus: afd_bus::Handle,
}

impl DaemonTimerHandler {
    async fn handle_lease_reaper(&self) {
        let mut wake_gateway = false;
        match self
            .runners
            .reap_expired_connections(afd_billing::RUN_NANOS_PER_SEC)
            .await
        {
            Ok(outcome) => {
                for fleet_id in outcome.fleets {
                    afd_bus::wake::publish(&self.bus, fleet_id).await;
                    wake_gateway = true;
                }
            }
            Err(error) => {
                let Logged { error_code, reason } = error.logged();
                tracing::warn!(
                    event = "timer_connection_lease_reaper_failed",
                    error_code,
                    reason
                );
            }
        }
        match self.runs.reap_expired_runs().await {
            Ok(fleets) => {
                for fleet_id in fleets {
                    afd_bus::wake::publish(&self.bus, fleet_id).await;
                    wake_gateway = true;
                }
            }
            Err(error) => {
                let Logged { error_code, reason } = error.logged();
                tracing::warn!(event = "timer_lease_reaper_failed", error_code, reason);
            }
        }
        if wake_gateway {
            self.gateway.recheck();
        }
        if let Some(next_expiry) = earliest_lease_expiry(&self.runners, &self.runs).await
            && let Err(error) = self
                .timer_store
                .ensure_system_timer(TimerType::LeaseReaper, next_expiry)
                .await
        {
            let Logged { error_code, reason } = error.logged();
            tracing::warn!(
                event = "timer_lease_reaper_rearm_failed",
                error_code,
                reason
            );
        }
    }

    async fn handle_approval_sweep(&self) {
        if let Err(error) = self.approvals.sweep_expired().await {
            let Logged { error_code, reason } = error.logged();
            tracing::warn!(event = "timer_approval_sweep_failed", error_code, reason);
        }
        if let Ok(Some(next_expiry)) = self.approvals.next_expiring_gate().await
            && let Err(error) = self
                .timer_store
                .ensure_system_timer(TimerType::ApprovalSweep, next_expiry)
                .await
        {
            let Logged { error_code, reason } = error.logged();
            tracing::warn!(
                event = "timer_approval_sweep_rearm_failed",
                error_code,
                reason
            );
        }
    }
}

async fn earliest_lease_expiry(runners: &Runners, runs: &Runs) -> Option<jiff::Timestamp> {
    let conn = runners.next_connection_expiry().await.ok().flatten();
    let run = runs.next_reap_expiry().await.ok().flatten();
    match (conn, run) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    }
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
            TimerType::LeaseReaper => {
                self.handle_lease_reaper().await;
                Ok(TimerOutcome::Fired)
            }
            TimerType::ApprovalSweep => {
                self.handle_approval_sweep().await;
                Ok(TimerOutcome::Fired)
            }
            TimerType::WaitRecheck => match self.durable_tasks.recheck_wait(timer).await {
                Ok(outcome) => Ok(outcome),
                Err(error) => {
                    let Logged { error_code, reason } = error.logged();
                    tracing::warn!(event = "timer_wait_recheck_failed", error_code, reason);
                    Ok(TimerOutcome::Fired)
                }
            },
            TimerType::HeadRefreshRetry => {
                match self.durable_tasks.handle_head_refresh_retry(timer).await {
                    Ok(outcome) => Ok(outcome),
                    Err(error) => {
                        let Logged { error_code, reason } = error.logged();
                        tracing::warn!(
                            event = "timer_head_refresh_retry_failed",
                            error_code,
                            reason
                        );
                        Ok(TimerOutcome::Fired)
                    }
                }
            }
            TimerType::OneShot | TimerType::Cron => Ok(TimerOutcome::Fired),
        }
    }
}

/// Starts [`TimerDispatcher`] under `supervisor`, subscribed to `af.timers.wake`,
/// and arms on-demand system timers only when live leases or pending gates exist.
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
    if let Some(next_expiry) = earliest_lease_expiry(plane.runners(), &plane.runs().runs).await {
        arm_on_boot(&store, TimerType::LeaseReaper, next_expiry).await;
    }
    if let Ok(Some(next_expiry)) = plane.approvals().next_expiring_gate().await {
        arm_on_boot(&store, TimerType::ApprovalSweep, next_expiry).await;
    }
    let turns = Turns::new(database.clone(), bus.clone(), Entropy::new());
    let handler = Arc::new(DaemonTimerHandler {
        turns: TurnTimerHandler::new(turns),
        runners: plane.runners().clone(),
        runs: plane.runs().runs.clone(),
        durable_tasks: plane.durable_tasks().clone(),
        approvals: plane.approvals().clone(),
        gateway: plane.runner_streams().clone(),
        timer_store: store,
        bus: bus.clone(),
    });
    let dispatcher = TimerDispatcher::new(database.clone(), handler).with_bus(bus);
    supervisor.spawn(TIMER_DISPATCHER, move |token| {
        dispatcher.run(Some(wake), token)
    });
    Ok(())
}

async fn arm_on_boot(store: &TimerStore, kind: TimerType, fire_at: jiff::Timestamp) {
    if let Err(error) = store.ensure_system_timer(kind, fire_at).await {
        let Logged { error_code, reason } = error.logged();
        tracing::warn!(
            event = "timer_system_seed_failed",
            timer_type = kind.as_str(),
            error_code,
            reason
        );
    }
}

#[cfg(test)]
#[path = "timers_tests.rs"]
mod tests;
