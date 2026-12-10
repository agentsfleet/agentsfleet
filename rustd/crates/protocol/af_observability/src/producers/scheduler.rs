//! Verified callbacks are counted once per answer; inventory arrives from a bounded sampler.
use crate::error::Result;
use crate::metrics::declared::scheduler as declared;
use crate::metrics::instrument::{Instruments, Reading};
use crate::metrics::label::scheduler::{
    FireOutcome, ScheduleState, SyncOutcome, TimerExactTiming, TimerOutcome, TimerType,
};
use crate::metrics::observed::Observed;
use crate::producers::installed;
use crate::semconv;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram};
use std::time::{Duration, Instant};

static COUNTS: [Observed; 7] = [const { Observed::new() }; 7];

/// The scheduler's instruments.
#[derive(Debug)]
pub struct Handles {
    fires: Counter<u64>,
    callbacks: Counter<u64>,
    duration: Histogram<f64>,
    lag: Histogram<f64>,
    syncs: Counter<u64>,
    timers_fired: Counter<u64>,
    timers_fire_lag: Histogram<f64>,
}
impl Handles {
    pub(super) fn claim(instruments: &Instruments) -> Result<Self> {
        instruments.gauge_u64(&declared::SCHEDULES, || {
            ScheduleState::ALL
                .iter()
                .zip(&COUNTS)
                .filter_map(|(state, count)| {
                    count.load().map(|value| Reading {
                        attributes: vec![KeyValue::new(semconv::LABEL_STATE, state.as_str())],
                        value,
                    })
                })
                .collect()
        })?;
        Ok(Self {
            fires: instruments.counter_u64(&declared::FIRES)?,
            callbacks: instruments.counter_u64(&declared::CALLBACKS)?,
            duration: instruments.histogram_f64(&declared::CALLBACK_DURATION)?,
            lag: instruments.histogram_f64(&declared::DISPATCH_LAG)?,
            syncs: instruments.counter_u64(&declared::SYNCS)?,
            timers_fired: instruments.counter_u64(&declared::TIMERS_FIRED)?,
            timers_fire_lag: instruments.histogram_f64(&declared::TIMERS_FIRE_LAG)?,
        })
    }
}
/// A pending verified callback; dropping before an answer records cancellation.
#[derive(Debug)]
pub struct Callback {
    started: Instant,
    outcome: FireOutcome,
}
impl Callback {
    /// Starts after signature validation, so forged requests cannot count as fires.
    #[must_use]
    pub fn begin() -> Self {
        Self {
            started: Instant::now(),
            outcome: FireOutcome::Cancelled,
        }
    }
    /// Classifies a completed answer without attaching callback identities.
    pub const fn answered(&mut self, outcome: FireOutcome) {
        self.outcome = outcome;
    }
}
impl Drop for Callback {
    fn drop(&mut self) {
        callback(self.outcome, self.started.elapsed());
    }
}
/// Records one completed or cancelled verified callback.
pub fn callback(outcome: FireOutcome, elapsed: Duration) {
    if let Some(producers) = installed() {
        let labels = [KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str())];
        producers.scheduler.callbacks.add(1, &labels);
        producers
            .scheduler
            .duration
            .record(elapsed.as_secs_f64(), &labels);
    }
}
/// Observes a known scheduled instant only for newly accepted work.
pub fn dispatched(scheduled: Option<jiff::Timestamp>, now: jiff::Timestamp) {
    if let Some(producers) = installed()
        && let Some(millis) =
            scheduled.and_then(|at| now.as_millisecond().checked_sub(at.as_millisecond()))
        && let Ok(millis) = u64::try_from(millis)
    {
        producers
            .scheduler
            .lag
            .record(Duration::from_millis(millis).as_secs_f64(), &[]);
    }
}
/// Records a completed reconciliation decision.
pub fn synced(outcome: SyncOutcome) {
    if let Some(producers) = installed() {
        producers.scheduler.syncs.add(
            1,
            &[KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str())],
        );
    }
}
/// Publishes a real database snapshot, or withdraws every count on read failure.
pub fn counts(values: Option<[u64; 7]>) {
    match values {
        Some(values) => {
            for (cell, value) in COUNTS.iter().zip(values) {
                cell.publish(value);
            }
        }
        None => {
            for cell in &COUNTS {
                cell.withdraw();
            }
        }
    }
}

/// Counts the durable turn even if a later one-shot retirement fails.
pub fn fired(replayed: bool) {
    if let Some(producers) = installed() {
        let outcome = if replayed {
            FireOutcome::Replayed
        } else {
            FireOutcome::Accepted
        };
        producers.scheduler.fires.add(
            1,
            &[KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str())],
        );
    }
}

/// Records one resolved PostgreSQL timer claim by bounded type and outcome.
pub fn timer_fired(timer_type: TimerType, outcome: TimerOutcome) {
    if let Some(producers) = installed() {
        producers.scheduler.timers_fired.add(
            1,
            &[
                KeyValue::new(semconv::LABEL_TIMER_TYPE, timer_type.as_str()),
                KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }
}

/// Records elapsed seconds between a timer's `fire_at` and its dispatcher claim.
pub fn timer_fire_lag(timer_type: TimerType, exact_timing: bool, lag: Duration) {
    if let Some(producers) = installed() {
        let exact = if exact_timing {
            TimerExactTiming::True
        } else {
            TimerExactTiming::False
        };
        producers.scheduler.timers_fire_lag.record(
            lag.as_secs_f64(),
            &[
                KeyValue::new(semconv::LABEL_TIMER_TYPE, timer_type.as_str()),
                KeyValue::new(semconv::LABEL_EXACT_TIMING, exact.as_str()),
            ],
        );
    }
}
