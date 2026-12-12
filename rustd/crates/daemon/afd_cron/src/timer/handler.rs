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
    /// System timer completed and must remain armed at or before the returned instant.
    RescheduleAt(jiff::Timestamp),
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
            Self::Fired | Self::RescheduleAt(_) => MetricTimerOutcome::Fired,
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

    /// Handles a claimed internal system timer (`wait_recheck`, `expiry_reaper`,
    /// `approval_sweep`, or `head_refresh_retry`).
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
    /// Returns [`TimerOutcome::CancelledRace`] when the target fleet or owning
    /// schedule is archived or deleted. One-off schedules (`once = true`) emit
    /// the structured `ScheduleFire` payload, deduplicate against `run-now`
    /// under `{fleet}:{schedule}:once`, and retire their `fleet.schedules` row
    /// once admitted.
    ///
    /// # Errors
    /// Propagates transient datastore failures so callers can log and observe them.
    pub async fn admit_timer_turn(&self, timer: &ClaimedTimer) -> Result<TimerOutcome> {
        let (Some(workspace), Some(fleet)) = (&timer.workspace_id, &timer.fleet_id) else {
            return Ok(TimerOutcome::CancelledRace);
        };
        let Some(spec) = self.resolve_turn_spec(timer, fleet).await? else {
            return Ok(TimerOutcome::CancelledRace);
        };
        let admitted = self
            .turns
            .admit_runnable(IncomingTurn {
                producer: spec.producer,
                key: Key::Repeated(&spec.key),
                fleet,
                workspace,
                actor: &spec.actor,
                event_type: TurnKind::Cron,
                request_json: &spec.request_json,
                reply: Reply::None,
                sender_id: None,
            })
            .await;
        match admitted {
            Ok(admitted) => {
                if let Some(schedule_id) = spec.retire_once_schedule {
                    let mut conn = self.turns.database().acquire().await?;
                    let _retired = sqlx::query(crate::sql::DELETE_ONE)
                        .bind(&schedule_id)
                        .bind(fleet)
                        .bind(Some(workspace))
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(crate::error::query("retire one-shot schedule"))?;
                }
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

    async fn resolve_turn_spec(
        &self,
        timer: &ClaimedTimer,
        fleet: &af_core::id::Uuid7,
    ) -> Result<Option<TimerTurnSpec>> {
        let Some(schedule_id) = &timer.schedule_id else {
            return Ok(Some(TimerTurnSpec {
                producer: Producer::TimerFire,
                actor: format!("timer:{}", timer.id.as_str()),
                key: format!("timer:{}:{}", timer.id.as_str(), timer.fired_count),
                request_json: serde_json::to_string(&json!({
                    "message": timer.prompt,
                    "timer_id": timer.id.as_str(),
                }))?,
                retire_once_schedule: None,
            }));
        };
        let Some(target) =
            crate::store::load_fire_target(self.turns.database(), schedule_id).await?
        else {
            return Ok(None);
        };
        let key = if target.once {
            format!("{fleet}:{schedule_id}:once")
        } else {
            format!("timer:{}:{}", timer.id.as_str(), timer.fired_count)
        };
        Ok(Some(TimerTurnSpec {
            producer: Producer::ScheduleFire,
            actor: crate::schedule_actor(schedule_id),
            key,
            request_json: crate::fire::body(schedule_id, &target)?,
            retire_once_schedule: target.once.then(|| schedule_id.clone()),
        }))
    }
}

struct TimerTurnSpec {
    producer: Producer,
    actor: String,
    key: String,
    request_json: String,
    retire_once_schedule: Option<af_core::id::Uuid7>,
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
