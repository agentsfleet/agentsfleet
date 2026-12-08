//! In-memory deterministic scheduler exercising real Blake3 cron jitter,
//! downtime skip, `max_iterations` exhaustion, early-cancel, and task-scoped cancel.

use std::collections::BTreeMap;
use std::time::Duration;

use af_core::id::Uuid7;
use jiff::{SignedDuration, Timestamp};

use super::FakeClock;
use crate::model::DEFAULT_TIMEZONE;
use crate::timer::{CancelCondition, TimerOutcome, TimerType, next_cron_fire};

/// One armed timer or recurring cron held inside [`FakeScheduler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledEntry {
    /// Timer identifier.
    pub id: Uuid7,
    /// Thread that owns a one-shot wake timer.
    pub thread_id: Option<Uuid7>,
    /// Durable task that owns a task-scoped timer.
    pub durable_task_id: Option<Uuid7>,
    /// Kind of timer (`OneShot`, `Cron`, or internal system sweep).
    pub timer_type: TimerType,
    /// Prompt delivered when the timer fires.
    pub prompt: String,
    /// Next scheduled fire timestamp.
    pub fire_at: Timestamp,
    /// Early-cancel predicate evaluated on inbound thread messages.
    pub cancel_condition: CancelCondition,
    /// Specific sender that cancels the timer when `cancel_condition == Sender`.
    pub cancel_sender_id: Option<Uuid7>,
    /// Five-field cron expression for recurring schedules.
    pub cron_expression: Option<String>,
    /// IANA timezone used to evaluate `cron_expression`.
    pub timezone: String,
    /// When `false`, deterministic Blake3 jitter spreads fires inside the slot.
    pub exact_timing: bool,
    /// Optional upper bound on fires before exhaustion.
    pub max_iterations: Option<u32>,
    /// Number of times this timer has fired so far.
    pub fired_count: u32,
    /// When `false`, cancelled when its owning durable task ends.
    pub daemon: bool,
    /// Timestamp when the timer was cancelled, if cancelled.
    pub cancelled_at: Option<Timestamp>,
    /// Timestamp when the timer settled as fired or exhausted.
    pub fired_at: Option<Timestamp>,
}

/// One fire produced by [`FakeScheduler::tick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiredEntry {
    /// Timer identifier that fired.
    pub id: Uuid7,
    /// Prompt delivered by this fire.
    pub prompt: String,
    /// Fake-clock timestamp when the fire occurred.
    pub fired_at: Timestamp,
    /// Cumulative fire count including this fire.
    pub fired_count: u32,
    /// Settlement outcome (`Fired` or `Exhausted`).
    pub outcome: TimerOutcome,
}

/// Deterministic in-memory timer/cron scheduler driven by [`FakeClock`].
#[derive(Debug, Clone)]
pub struct FakeScheduler {
    clock: FakeClock,
    entries: BTreeMap<Uuid7, ScheduledEntry>,
    history: Vec<FiredEntry>,
}

impl FakeScheduler {
    /// Creates an empty fake scheduler bound to `clock`.
    #[must_use]
    pub const fn new(clock: FakeClock) -> Self {
        Self {
            clock,
            entries: BTreeMap::new(),
            history: Vec::new(),
        }
    }

    /// Returns the underlying [`FakeClock`].
    #[must_use]
    pub const fn clock(&self) -> &FakeClock {
        &self.clock
    }

    /// Arms a one-shot timer firing `delay` after `clock.now()`.
    pub fn arm_one_shot(
        &mut self,
        id: Uuid7,
        thread_id: Option<Uuid7>,
        delay: Duration,
        prompt: impl Into<String>,
        cancel_condition: CancelCondition,
        cancel_sender_id: Option<Uuid7>,
    ) -> Option<Timestamp> {
        let now = self.clock.now();
        let signed = SignedDuration::try_from(delay).ok()?;
        let fire_at = now.checked_add(signed).ok()?;
        self.entries.insert(
            id.clone(),
            ScheduledEntry {
                id,
                thread_id,
                durable_task_id: None,
                timer_type: TimerType::OneShot,
                prompt: prompt.into(),
                fire_at,
                cancel_condition,
                cancel_sender_id,
                cron_expression: None,
                timezone: DEFAULT_TIMEZONE.to_owned(),
                exact_timing: true,
                max_iterations: Some(1),
                fired_count: 0,
                daemon: false,
                cancelled_at: None,
                fired_at: None,
            },
        );
        Some(fire_at)
    }

    /// Arms a recurring cron using the real Blake3 jitter computation.
    #[expect(
        clippy::too_many_arguments,
        reason = "deterministic test-util constructor mirrors thread.timers fields"
    )]
    pub fn arm_cron(
        &mut self,
        id: Uuid7,
        durable_task_id: Option<Uuid7>,
        cron_expression: &str,
        timezone: &str,
        prompt: impl Into<String>,
        exact_timing: bool,
        max_iterations: Option<u32>,
        daemon: bool,
    ) -> Option<Timestamp> {
        let now = self.clock.now();
        let fire_at = next_cron_fire(&id, 0, cron_expression, timezone, now, exact_timing)?;
        self.entries.insert(
            id.clone(),
            ScheduledEntry {
                id,
                thread_id: None,
                durable_task_id,
                timer_type: TimerType::Cron,
                prompt: prompt.into(),
                fire_at,
                cancel_condition: CancelCondition::Never,
                cancel_sender_id: None,
                cron_expression: Some(cron_expression.to_owned()),
                timezone: timezone.to_owned(),
                exact_timing,
                max_iterations,
                fired_count: 0,
                daemon,
                cancelled_at: None,
                fired_at: None,
            },
        );
        Some(fire_at)
    }

    /// Cancels armed timers on `thread_id` matching `any` or `sender = sender_id`.
    pub fn cancel_matching_on_message(
        &mut self,
        thread_id: &Uuid7,
        sender_id: Option<&Uuid7>,
    ) -> usize {
        let now = self.clock.now();
        let mut count = 0;
        for entry in self.entries.values_mut() {
            if entry.cancelled_at.is_some()
                || entry.fired_at.is_some()
                || entry.thread_id.as_ref() != Some(thread_id)
            {
                continue;
            }
            let matches = match entry.cancel_condition {
                CancelCondition::Never => false,
                CancelCondition::Any => true,
                CancelCondition::Sender => {
                    sender_id.is_some() && entry.cancel_sender_id.as_ref() == sender_id
                }
            };
            if matches {
                entry.cancelled_at = Some(now);
                count += 1;
            }
        }
        count
    }

    /// Cancels all active non-daemon (`daemon = false`) timers owned by `durable_task_id`.
    pub fn cancel_for_task(&mut self, durable_task_id: &Uuid7) -> usize {
        let now = self.clock.now();
        let mut count = 0;
        for entry in self.entries.values_mut() {
            if entry.cancelled_at.is_none()
                && entry.fired_at.is_none()
                && !entry.daemon
                && entry.durable_task_id.as_ref() == Some(durable_task_id)
            {
                entry.cancelled_at = Some(now);
                count += 1;
            }
        }
        count
    }

    /// Fires every active timer with `fire_at <= clock.now()`, skipping missed
    /// cron boundaries cleanly after clock jumps.
    pub fn tick(&mut self) -> Vec<FiredEntry> {
        let now = self.clock.now();
        let mut fired = Vec::new();
        for entry in self.entries.values_mut() {
            if entry.cancelled_at.is_some() || entry.fired_at.is_some() || entry.fire_at > now {
                continue;
            }
            entry.fired_count = entry.fired_count.saturating_add(1);
            let outcome = advance_entry(entry, now);
            let event = FiredEntry {
                id: entry.id.clone(),
                prompt: entry.prompt.clone(),
                fired_at: now,
                fired_count: entry.fired_count,
                outcome,
            };
            self.history.push(event.clone());
            fired.push(event);
        }
        fired
    }

    /// Returns a snapshot of an armed or settled entry by identifier.
    #[must_use]
    pub fn get(&self, id: &Uuid7) -> Option<&ScheduledEntry> {
        self.entries.get(id)
    }

    /// All fires recorded so far in chronological order.
    #[must_use]
    pub fn history(&self) -> &[FiredEntry] {
        &self.history
    }
}

fn advance_entry(entry: &mut ScheduledEntry, now: Timestamp) -> TimerOutcome {
    match entry.timer_type {
        TimerType::Cron => {
            if entry
                .max_iterations
                .is_some_and(|max| entry.fired_count >= max)
            {
                entry.fired_at = Some(now);
                return TimerOutcome::Exhausted;
            }
            let next = entry.cron_expression.as_deref().and_then(|expr| {
                next_cron_fire(
                    &entry.id,
                    entry.fired_count,
                    expr,
                    &entry.timezone,
                    now,
                    entry.exact_timing,
                )
            });
            if let Some(next_at) = next {
                entry.fire_at = next_at;
                TimerOutcome::Fired
            } else {
                entry.fired_at = Some(now);
                TimerOutcome::Exhausted
            }
        }
        _ => {
            entry.fired_at = Some(now);
            TimerOutcome::Fired
        }
    }
}
