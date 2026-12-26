//! Deterministic Blake3 jitter and downtime-skipping next-fire math for native crons.

use std::time::Duration;

use af_core::id::Uuid7;
use jiff::{SignedDuration, Timestamp};

/// Maximum jitter spread applied to any recurring cron interval.
// limit: SC01
pub const MAX_JITTER: Duration = Duration::from_secs(60);

/// Fallback interval assumed when a cron has no following boundary after the next match.
const FALLBACK_INTERVAL: Duration = Duration::from_secs(60);

/// Computes deterministic jitter in `[0, min(interval / 4, 60s))` from
/// `u64::from_le_bytes(blake3(timer_id || fired_count)[..8])`.
///
/// Returns [`Duration::ZERO`] when `exact_timing` is `true` or the jitter cap is under 1 second.
#[must_use]
pub fn jitter_offset(
    timer_id: &Uuid7,
    fired_count: u32,
    interval: Duration,
    exact_timing: bool,
) -> Duration {
    if exact_timing {
        return Duration::ZERO;
    }
    let cap_secs = (interval / 4).min(MAX_JITTER).as_secs();
    if cap_secs == 0 {
        return Duration::ZERO;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(timer_id.as_str().as_bytes());
    hasher.update(&fired_count.to_le_bytes());
    let digest = hasher.finalize();
    let bytes = digest.as_bytes();
    let sample = u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);
    Duration::from_secs(sample % cap_secs)
}

/// Computes the next future fire instant strictly after `after`, skipping any missed
/// boundaries during downtime and applying deterministic Blake3 jitter unless `exact_timing`.
#[must_use]
pub fn next_cron_fire(
    timer_id: &Uuid7,
    fired_count: u32,
    cron: &str,
    timezone: &str,
    after: Timestamp,
    exact_timing: bool,
) -> Option<Timestamp> {
    let next_boundary = crate::next::next_fire(cron, timezone, after)?;
    let interval = crate::next::next_fire(cron, timezone, next_boundary)
        .and_then(|following| {
            let diff = following.duration_since(next_boundary);
            u64::try_from(diff.as_secs()).ok().map(Duration::from_secs)
        })
        .unwrap_or(FALLBACK_INTERVAL);
    let offset = jitter_offset(timer_id, fired_count, interval, exact_timing);
    let signed = SignedDuration::try_from(offset).ok()?;
    next_boundary.checked_add(signed).ok()
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "unit tests assert deterministic cron jitter fixtures"
)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use af_core::id::Uuid7;
    use jiff::Timestamp;

    use super::{MAX_JITTER, jitter_offset, next_cron_fire};

    #[test]
    fn test_cron_jitter_is_deterministic_exact_opts_out_and_skips_downtime() {
        let base = Timestamp::constant(1_760_000_100, 0); // 2025-10-09T08:55:00Z
        let ids: Vec<Uuid7> = (0..100u16)
            .map(|n| {
                let raw = format!("0195b4ba-8d3a-7f13-8abc-{n:012x}");
                Uuid7::parse(&raw).expect("valid fixture uuid")
            })
            .collect();

        let mut offsets = BTreeSet::new();
        for id in &ids {
            let first =
                next_cron_fire(id, 0, "*/5 * * * *", "UTC", base, false).expect("next cron fire");
            let second =
                next_cron_fire(id, 0, "*/5 * * * *", "UTC", base, false).expect("second cron fire");
            assert_eq!(first, second, "Blake3 jitter must be deterministic");

            let exact =
                next_cron_fire(id, 0, "*/5 * * * *", "UTC", base, true).expect("exact cron fire");
            assert_eq!(
                exact.as_second().rem_euclid(300),
                0,
                "exact_timing fires at :00"
            );
            let delta = first.as_second() - exact.as_second();
            assert!(
                (0..60).contains(&delta),
                "5-minute cron jitter must stay in [0s, 60s), got {delta}s"
            );
            offsets.insert(delta);
        }
        assert!(
            offsets.len() > 25,
            "100 cron IDs should spread across [0s, 60s), got {} distinct offsets",
            offsets.len()
        );

        let first_id = ids.first().expect("100 fixture ids");
        // Downtime skip: advancing 3 hours (36 missed 5-minute ticks) produces a single
        // future fire strictly after the post-downtime timestamp.
        let after_downtime = Timestamp::constant(base.as_second() + 3 * 3600, 0);
        let resumed = next_cron_fire(first_id, 1, "*/5 * * * *", "UTC", after_downtime, true)
            .expect("post-downtime cron fire");
        assert!(resumed > after_downtime);
        assert!(
            resumed.as_second() - after_downtime.as_second() <= 300,
            "downtime recovery skips missed ticks to the single next future boundary"
        );

        // Short interval uses interval / 4 instead of 60s.
        let small = jitter_offset(first_id, 0, Duration::from_secs(60), false);
        assert!(small < Duration::from_secs(15));
        assert_eq!(
            jitter_offset(first_id, 0, MAX_JITTER * 10, true),
            Duration::ZERO
        );
    }
}
