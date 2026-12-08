//! Multi-replica PostgreSQL timer dispatcher supervised by `agentsfleetd` (`M266_001` §2–§4).

use std::sync::Arc;
use std::time::Duration;

use af_core::{
    clock,
    error_code::{Coded as _, Logged},
};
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
use afd_turns::Turns;
use async_trait::async_trait;

use crate::plane::ServingPlane;
use crate::supervisor::Supervisor;

/// Supervised task name for the PostgreSQL timer dispatcher.
pub const TIMER_DISPATCHER: &str = "cron:timers";

/// Composite daemon timer handler routing `one_shot`/`cron` to turn admission and
/// internal system timers to their domain owners (`M266_001` §4).
#[derive(Debug)]
struct DaemonTimerHandler {
    turns: TurnTimerHandler,
    runs: Runs,
    durable_tasks: DurableTasks,
    approvals: Inbox,
    gateway: Gateway,
    bus: afd_bus::Handle,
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
                match self.runs.reap_expired_runs(clock::now()).await {
                    Ok(fleets) => {
                        for fleet_id in fleets {
                            afd_bus::wake::publish(&self.bus, fleet_id).await;
                        }
                        self.gateway.recheck();
                    }
                    Err(error) => {
                        let Logged { error_code, reason } = error.logged();
                        tracing::warn!(
                            event = "timer_lease_reaper_failed",
                            error_code,
                            reason
                        );
                    }
                }
                Ok(TimerOutcome::Fired)
            }
            TimerType::ExpiredTaskSweep => {
                if let Err(error) = self.durable_tasks.sweep_expired().await {
                    let Logged { error_code, reason } = error.logged();
                    tracing::warn!(
                        event = "timer_expired_task_sweep_failed",
                        error_code,
                        reason
                    );
                }
                Ok(TimerOutcome::Fired)
            }
            TimerType::ApprovalSweep => {
                if let Err(error) = self.approvals.sweep_expired().await {
                    let Logged { error_code, reason } = error.logged();
                    tracing::warn!(
                        event = "timer_approval_sweep_failed",
                        error_code,
                        reason
                    );
                }
                Ok(TimerOutcome::Fired)
            }
            TimerType::WaitRecheck => match self.durable_tasks.recheck_wait(timer).await {
                Ok(outcome) => Ok(outcome),
                Err(error) => {
                    let Logged { error_code, reason } = error.logged();
                    tracing::warn!(
                        event = "timer_wait_recheck_failed",
                        error_code,
                        reason
                    );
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
/// and ensures the periodic cluster system timers are armed idempotently.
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
    let now = clock::now();
    for (kind, delay) in [
        (TimerType::LeaseReaper, Duration::from_secs(5)),
        (TimerType::ExpiredTaskSweep, Duration::from_secs(30)),
        (TimerType::ApprovalSweep, Duration::from_secs(30)),
    ] {
        if let Err(error) = store.ensure_system_timer(kind, clock::after(now, delay)).await {
            let Logged { error_code, reason } = error.logged();
            tracing::warn!(
                event = "timer_system_seed_failed",
                timer_type = kind.as_str(),
                error_code,
                reason
            );
        }
    }
    let turns = Turns::new(database.clone(), bus.clone(), Entropy::new());
    let handler = Arc::new(DaemonTimerHandler {
        turns: TurnTimerHandler::new(turns),
        runs: plane.runs().runs.clone(),
        durable_tasks: plane.durable_tasks().clone(),
        approvals: plane.approvals().clone(),
        gateway: plane.runner_streams().clone(),
        bus,
    });
    let dispatcher = TimerDispatcher::new(database.clone(), handler);
    supervisor.spawn(TIMER_DISPATCHER, move |token| {
        dispatcher.run(Some(wake), token)
    });
    Ok(())
}
