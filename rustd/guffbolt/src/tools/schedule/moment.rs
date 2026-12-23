//! When a job's expression next matches, read in its zone: the one piece of
//! calendar arithmetic the local scheduler does.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use philiprehberger_cron_parser::{CronExpr, DateTime as CronTime};

use crate::tools::{Refusal, code};

/// What an expression the grammar refuses reads back, before the reason.
const BAD_CRON: &str = "cron must be five fields: minute, hour, day of month, month, day of week";
/// What an expression that never fires reads back.
const NEVER: &str = "cron never matches a moment";
/// What a zone the database lacks reads back, before the name.
const BAD_ZONE: &str = "timezone is not an IANA zone:";

/// The first moment after `from` that `cron` matches, read in `timezone`, or
/// why it has none.
pub(super) fn next_after(
    cron: &str,
    timezone: &str,
    from: Timestamp,
) -> Result<Timestamp, Refusal> {
    let invalid = |detail: String| Refusal::new(code::INVALID_ARGUMENTS, detail);
    let expression =
        CronExpr::parse(cron).map_err(|refused| invalid(format!("{BAD_CRON}: {refused}")))?;
    let zone =
        TimeZone::get(timezone).map_err(|_unknown| invalid(format!("{BAD_ZONE} {timezone}")))?;
    let civil = from.to_zoned_datetime(zone.clone()).datetime();
    let after = CronTime {
        year: i32::from(civil.year()),
        month: u8::try_from(civil.month()).unwrap_or_default(),
        day: u8::try_from(civil.day()).unwrap_or_default(),
        hour: u8::try_from(civil.hour()).unwrap_or_default(),
        minute: u8::try_from(civil.minute()).unwrap_or_default(),
        second: u8::try_from(civil.second()).unwrap_or_default(),
    };
    let next = expression
        .next_from(&after)
        .ok_or_else(|| invalid(NEVER.to_owned()))?;
    let fields = [next.month, next.day, next.hour, next.minute]
        .map(|field| i8::try_from(field).unwrap_or_default());
    let [month, day, hour, minute] = fields;
    // A civil time the zone repeats names two instants. The earlier one can
    // sit at or before `from`, which would hand the same timer over on every
    // poll of the repeated hour, so the later one stands in when it does.
    i16::try_from(next.year)
        .ok()
        .and_then(|year| jiff::civil::DateTime::new(year, month, day, hour, minute, 0, 0).ok())
        .map(|moment| zone.to_ambiguous_timestamp(moment))
        .and_then(|ambiguous| {
            let ahead = |instant: &Timestamp| *instant > from;
            ambiguous
                .compatible()
                .ok()
                .filter(ahead)
                .or_else(|| ambiguous.later().ok().filter(ahead))
        })
        .ok_or_else(|| invalid(NEVER.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_whose_next_fire_is_beyond_the_timestamp_range_is_refused() {
        let from = Timestamp::MAX;

        let next = next_after("0 0 1 1 *", "UTC", from);

        assert_eq!(
            next,
            Err(Refusal::new(
                code::INVALID_ARGUMENTS,
                "cron never matches a moment"
            ))
        );
    }

    #[test]
    fn a_schedule_that_cannot_match_a_calendar_day_is_refused() {
        let next = next_after("0 0 31 2 *", "UTC", Timestamp::UNIX_EPOCH);

        assert_eq!(
            next,
            Err(Refusal::new(
                code::INVALID_ARGUMENTS,
                "cron never matches a moment"
            ))
        );
    }
}
