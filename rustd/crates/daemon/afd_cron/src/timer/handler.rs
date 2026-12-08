//! Inverted domain handler boundary for [`super::TimerDispatcher`].
//!
//! Keeping this trait in `afd_cron` preserves the strict crate DAG: `afd_cron`
//! dispatches timers without depending on `afd_fleet`, `afd_approval`, or
//! `afd_gateway`, while `daemon/main` wires the concrete handlers at startup.

use std::fmt;

use af_observability::metrics::label::scheduler::TimerOutcome as MetricTimerOutcome;
use af_wire::turn::TurnKind;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use async_trait::async_trait;
use serde_json::json;

use super::model::ClaimedTimer;
use crate::error::Result;

/// Resolution outcome returned by [`TimerHandler`] and recorded in metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerOutcome {
    /// Timer work dispatched normally.
    Fired,
    /// Owning fleet or task was no longer runnable when the timer fired.
    CancelledRace,
    /// Bounded recurring cron exhausted its `max_iterations` cap.
    Exhausted,
}

impl TimerOutcome {
    /// Matching OpenTelemetry metric label variant.
    #[must_use]
    pub const fn metric_label(self) -> MetricTimerOutcome {
        match self {
            Self::Fired => MetricTimerOutcome::Fired,
            Self::CancelledRace => MetricTimerOutcome::CancelledRace,
            Self::Exhausted => MetricTimerOutcome::Exhausted,
        }
    }
}

/// Domain callbacks invoked by [`super::TimerDispatcher`] after committing a claim.
#[async_trait]
pub trait TimerHandler: Send + Sync + fmt::Debug {
    /// Handles a claimed one-shot timer.
    async fn handle_one_shot(&self, timer: &ClaimedTimer) -> Result<TimerOutcome>;

    /// Handles a claimed recurring cron timer.
    async fn handle_cron(&self, timer: &ClaimedTimer) -> Result<TimerOutcome>;

    /// Handles a claimed internal system timer (`wait_recheck`, `lease_reaper`,
    /// `expired_task_sweep`, `approval_sweep`, or `head_refresh_retry`).
    async fn handle_system(&self, timer: &ClaimedTimer) -> Result<TimerOutcome>;
}

/// Standard turn-admission handler for `one_shot` and `cron` timers.
#[derive(Debug, Clone)]
pub struct TurnTimerHandler {
    turns: Turns,
}

impl TurnTimerHandler {
    /// Creates a turn-admission timer handler over `turns`.
    #[must_use]
    pub const fn new(turns: Turns) -> Self {
        Self { turns }
    }

    /// Admits one timer-triggered turn through [`Turns::admit_runnable`].
    ///
    /// Returns [`TimerOutcome::CancelledRace`] when the target fleet is archived or deleted.
    ///
    /// # Errors
    /// Propagates transient datastore failures so callers can log and observe them.
    pub async fn admit_timer_turn(&self, timer: &ClaimedTimer) -> Result<TimerOutcome> {
        let (Some(workspace), Some(fleet)) = (&timer.workspace_id, &timer.fleet_id) else {
            return Ok(TimerOutcome::CancelledRace);
        };
        let (producer, event_type, actor) = timer.schedule_id.as_ref().map_or_else(
            || {
                (
                    Producer::TimerFire,
                    TurnKind::Cron,
                    format!("timer:{}", timer.id.as_str()),
                )
            },
            |schedule_id| {
                (
                    Producer::ScheduleFire,
                    TurnKind::Cron,
                    crate::schedule_actor(schedule_id),
                )
            },
        );
        let key = format!("timer:{}:{}", timer.id.as_str(), timer.fired_count);
        let request_json = serde_json::to_string(&json!({
            "message": timer.prompt,
            "timer_id": timer.id.as_str(),
        }))?;
        let admitted = self
            .turns
            .admit_runnable(IncomingTurn {
                producer,
                key: Key::Repeated(&key),
                fleet,
                workspace,
                actor: &actor,
                event_type,
                request_json: &request_json,
                reply: Reply::None,
                sender_id: None,
            })
            .await;
        match admitted {
            Ok(admitted) => {
                if !admitted.replayed {
                    afd_turns::view::activity::announce(&self.turns.streams(), fleet).await;
                }
                Ok(if timer.exhausted {
                    TimerOutcome::Exhausted
                } else {
                    TimerOutcome::Fired
                })
            }
            Err(refused) if refused.is_fleet_absent() || refused.not_runnable().is_some() => {
                Ok(TimerOutcome::CancelledRace)
            }
            Err(other) => Err(other.into()),
        }
    }
}

#[async_trait]
impl TimerHandler for TurnTimerHandler {
    async fn handle_one_shot(&self, timer: &ClaimedTimer) -> Result<TimerOutcome> {
        self.admit_timer_turn(timer).await
    }

    async fn handle_cron(&self, timer: &ClaimedTimer) -> Result<TimerOutcome> {
        self.admit_timer_turn(timer).await
    }

    async fn handle_system(&self, _timer: &ClaimedTimer) -> Result<TimerOutcome> {
        Ok(TimerOutcome::Fired)
    }
}
