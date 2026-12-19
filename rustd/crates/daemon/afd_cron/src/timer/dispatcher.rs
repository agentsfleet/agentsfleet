//! Multi-replica PostgreSQL timer dispatcher with adaptive `MIN(fire_at)` sleep,
//! debounced NATS `af.timers.wake` hints, and `FOR UPDATE SKIP LOCKED` claims.

use std::sync::Arc;
use std::time::Duration;

use af_core::error_code::{Coded as _, Logged};
use af_observability::producers::scheduler as metrics;
use afd_bus::{Handle, Subject, Subscription};
use afd_db::Db;
use tokio_util::sync::CancellationToken;

use super::claim::{self, CLAIM_BATCH_LIMIT, PendingClaim};
use super::handler::{TimerHandler, TimerOutcome};
use super::model::{ClaimedTimer, TimerType};
use crate::error::Result;

/// Retry delay used ONLY when Postgres returns an error; never used while idle.
const DB_ERROR_RETRY: Duration = Duration::from_secs(5);
/// Floor delay when a pass claims zero rows while a due row is locked by a peer replica.
const CONTENDED_RETRY_FLOOR: Duration = Duration::from_millis(200);

/// Coalescing window applied to bursty `af.timers.wake` hints.
pub const DEFAULT_WAKE_DEBOUNCE: Duration = Duration::from_millis(100);

const EVENT_CLAIM_FAILED: &str = "timer_claim_failed";
const EVENT_DISPATCH_FAILED: &str = "timer_dispatch_failed";
const EVENT_NEXT_DUE_FAILED: &str = "timer_next_due_failed";
const EVENT_WAKE_CLOSED: &str = "timer_wake_closed";

/// Multi-replica PostgreSQL timer dispatcher.
#[derive(Debug)]
pub struct TimerDispatcher {
    database: Db,
    handler: Arc<dyn TimerHandler>,
    bus: Option<Handle>,
    wake_debounce: Duration,
}

impl TimerDispatcher {
    /// Builds a zero-idle-poll dispatcher with the default 100ms wake debounce.
    #[must_use]
    pub fn new(database: Db, handler: Arc<dyn TimerHandler>) -> Self {
        Self {
            database,
            handler,
            bus: None,
            wake_debounce: DEFAULT_WAKE_DEBOUNCE,
        }
    }

    /// Attaches the NATS bus handle so failed-claim releases wake another replica immediately.
    #[must_use]
    pub fn with_bus(mut self, bus: Handle) -> Self {
        self.bus = Some(bus);
        self
    }

    /// Overrides the NATS wake debounce window.
    #[must_use]
    pub const fn with_wake_debounce(mut self, wake_debounce: Duration) -> Self {
        self.wake_debounce = wake_debounce;
        self
    }

    /// Claims up to 64 due timers in one short transaction, then dispatches each through
    /// the configured [`TimerHandler`] and records metrics.
    ///
    /// Returns the number of claimed timers.
    ///
    /// # Errors
    /// Propagates database errors encountered during the claim transaction.
    pub async fn claim_and_dispatch_once(&self) -> Result<usize> {
        let claimed = claim::claim_pending_batch(&self.database).await?;
        let count = claimed.len();
        for pending in &claimed {
            self.dispatch_one(pending).await;
        }
        Ok(count)
    }

    /// Runs the zero-idle-poll claim/sleep loop until `token` is cancelled.
    pub async fn run(self, mut wake: Option<Subscription>, token: CancellationToken) {
        let full_batch = usize::try_from(CLAIM_BATCH_LIMIT).unwrap_or(64);
        while !token.is_cancelled() {
            if wake.is_none()
                && let Some(bus) = &self.bus
                && let Ok(resubscribed) = bus.subscribe(&Subject::TimersWake).await
            {
                wake = Some(resubscribed);
            }
            let next_due = match self.claim_and_dispatch_once().await {
                Ok(claimed) if claimed >= full_batch => continue,
                Ok(claimed) => match claim::next_due_delay(&self.database).await {
                    Ok(delay) => delay.map(|d| {
                        let bounded = if claimed == 0 {
                            d.max(CONTENDED_RETRY_FLOOR)
                        } else {
                            d
                        };
                        tokio::time::Instant::now() + bounded
                    }),
                    Err(failure) => Some(retry_on_error(EVENT_NEXT_DUE_FAILED, &failure)),
                },
                Err(failure) => Some(retry_on_error(EVENT_CLAIM_FAILED, &failure)),
            };
            // While the NATS wake subscription is absent on a bus-backed dispatcher,
            // cap idle sleep so newly inserted timers cannot starve until restart.
            let sleep_until = if wake.is_none() && self.bus.is_some() {
                let cap = tokio::time::Instant::now() + DB_ERROR_RETRY;
                Some(next_due.map_or(cap, |due| due.min(cap)))
            } else {
                next_due
            };
            tokio::select! {
                biased;
                () = token.cancelled() => break,
                () = afd_bus::sleep_until_some(sleep_until) => {}
                () = pinged(&mut wake) => {
                    debounce(&mut wake, self.wake_debounce, &token).await;
                }
            }
        }
    }

    async fn dispatch_one(&self, pending: &PendingClaim) {
        let timer = &pending.timer;
        let lag = fire_lag(timer);
        let outcome = match timer.timer_type {
            TimerType::OneShot => self.handler.handle_one_shot(timer).await,
            TimerType::Cron => self.handler.handle_cron(timer).await,
            TimerType::WaitRecheck
            | TimerType::ExpiryReaper
            | TimerType::ApprovalSweep
            | TimerType::HeadRefreshRetry => self.handler.handle_system(timer).await,
        };
        match outcome {
            Ok(outcome) => {
                match outcome {
                    TimerOutcome::CancelledRace => {
                        if let Err(failure) =
                            claim::mark_cancelled_race(&self.database, &timer.id).await
                        {
                            log_error(EVENT_DISPATCH_FAILED, &failure);
                        }
                    }
                    TimerOutcome::RescheduleAt(next_at) => {
                        if let Err(failure) =
                            claim::reschedule_system_claim(&self.database, pending, next_at).await
                        {
                            log_error(EVENT_DISPATCH_FAILED, &failure);
                        }
                    }
                    TimerOutcome::Fired | TimerOutcome::Exhausted => {
                        if let Err(failure) = claim::complete_claim(&self.database, pending).await {
                            log_error(EVENT_DISPATCH_FAILED, &failure);
                        }
                    }
                }
                let final_outcome = if timer.exhausted && outcome == TimerOutcome::Fired {
                    TimerOutcome::Exhausted
                } else {
                    outcome
                };
                let label_type = timer.timer_type.metric_label();
                metrics::timer_fired(label_type, final_outcome.metric_label());
                metrics::timer_fire_lag(label_type, timer.exact_timing, lag);
            }
            Err(failure) => {
                let Logged { error_code, reason } = failure.logged();
                let timer_id = timer.id.as_str();
                let timer_type = timer.timer_type.as_str();
                let event = EVENT_DISPATCH_FAILED;
                tracing::warn!(timer_id, timer_type, error_code, reason, event);
                match claim::release_failed_claim(&self.database, pending).await {
                    Ok(true) => {
                        if let Some(bus) = &self.bus {
                            let subject = Subject::TimersWake;
                            let outcome = bus.publish(&subject, "").await;
                            afd_bus::observe_notification(&subject, outcome);
                        }
                    }
                    Ok(false) => {}
                    Err(release_err) => log_error(EVENT_DISPATCH_FAILED, &release_err),
                }
            }
        }
    }
}

async fn debounce(
    wake: &mut Option<Subscription>,
    wake_debounce: Duration,
    token: &CancellationToken,
) {
    if wake_debounce.is_zero() {
        return;
    }
    let deadline = tokio::time::Instant::now() + wake_debounce;
    loop {
        tokio::select! {
            biased;
            () = token.cancelled() => return,
            () = tokio::time::sleep_until(deadline) => return,
            () = pinged(wake) => {}
        }
    }
}

fn fire_lag(timer: &ClaimedTimer) -> Duration {
    let diff = timer.claimed_at.duration_since(timer.fire_at);
    if diff.is_negative() {
        return Duration::ZERO;
    }
    Duration::try_from(diff).unwrap_or(Duration::ZERO)
}

async fn pinged(wake: &mut Option<Subscription>) {
    let Some(subscription) = wake.as_mut() else {
        return std::future::pending().await;
    };
    if let Err(failure) = subscription.recv().await {
        let error_code = failure.code().as_str();
        let reason = failure.reason();
        let event = EVENT_WAKE_CLOSED;
        tracing::warn!(error_code, reason, event);
        *wake = None;
    }
}

fn retry_on_error(event: &'static str, failure: &crate::Error) -> tokio::time::Instant {
    log_error(event, failure);
    tokio::time::Instant::now() + DB_ERROR_RETRY
}

fn log_error(event: &'static str, failure: &crate::Error) {
    let Logged { error_code, reason } = failure.logged();
    tracing::warn!(error_code, reason, event);
}

#[cfg(test)]
#[path = "dispatcher_tests.rs"]
mod tests;
