//! Whether a schedule will run, and when, as the server reads it at one instant.

use afd_api_wire::schedule::RunState;
use jiff::Timestamp;
use philiprehberger_cron_parser::CronExpr;

use crate::model::{DesiredStatus, Schedule};
use crate::next::next_fire;

/// `schedule`'s run state at `now`, with the next run when there is one.
#[must_use]
pub(crate) fn upcoming(schedule: &Schedule, now: Timestamp) -> (RunState, Option<Timestamp>) {
    match schedule.desired_status {
        DesiredStatus::Paused => (RunState::Paused, None),
        DesiredStatus::Active => next_match(schedule, now)
            .map_or((RunState::NextRunUnavailable, None), |at| {
                (RunState::Scheduled, Some(at))
            }),
    }
}

/// The expression in words, with its zone.
#[must_use]
pub(crate) fn describe(cron: &str, timezone: &str) -> String {
    if cron == "@once" {
        return format!("One-time ({timezone})");
    }
    let words = CronExpr::parse(cron).map_or_else(
        |_| cron.to_owned(),
        |parsed| past_midnight(cron, parsed.describe()),
    );
    format!("{words} ({timezone})")
}

/// Restores minute formatting dropped by `philiprehberger-cron-parser` 0.3.0 in hour 0.
fn past_midnight(cron: &str, words: String) -> String {
    match cron.split_whitespace().next().map(str::parse::<u8>) {
        Some(Ok(minute)) if minute > 0 => {
            words.replacen("At 12:00 AM", &format!("At 12:{minute:02} AM"), 1)
        }
        _ => words,
    }
}

/// Next fire instant for an active schedule: prefers the authoritative active
/// `loops.timers.fire_at` when present, falling back to cron evaluation for
/// recurring schedules if constructed directly in memory.
fn next_match(schedule: &Schedule, now: Timestamp) -> Option<Timestamp> {
    if let Some(at) = schedule.next_fire_at {
        if schedule.once {
            return (at > now).then_some(at);
        }
        return Some(at);
    }
    if schedule.once || schedule.max_iterations.is_some() {
        None
    } else {
        next_fire(&schedule.cron, &schedule.timezone, now)
    }
}

#[cfg(test)]
mod tests;
