use jiff::Timestamp;

use super::next_fire;

/// 2026-03-15T09:04:30Z.
const MAR_15_0904_30: Timestamp = Timestamp::constant(1_773_565_470, 0);

/// 2026-03-15T09:05:00Z, the minute after [`MAR_15_0904_30`].
const MAR_15_0905: Timestamp = Timestamp::constant(1_773_565_500, 0);

/// 2027-03-15T09:05:00Z, the same minute a year on.
const MAR_15_2027_0905: Timestamp = Timestamp::constant(1_805_101_500, 0);

/// 2026-03-15T09:04:59.999Z, one millisecond short of [`MAR_15_0905`].
const MAR_15_0904_59_999: Timestamp = Timestamp::constant(1_773_565_499, 999_000_000);

#[test]
fn a_one_off_minute_still_ahead_matches_this_year() {
    let next = next_fire("5 9 15 3 *", "UTC", MAR_15_0904_30);
    assert_eq!(next, Some(MAR_15_0905));
}

#[test]
fn a_one_off_minute_already_passed_matches_next_year() {
    let next = next_fire("5 9 15 3 *", "UTC", MAR_15_0905);
    assert_eq!(
        next,
        Some(MAR_15_2027_0905),
        "a passed minute matches a year out"
    );
}

#[test]
fn a_stamp_inside_the_minute_before_still_matches_this_year() {
    // A row stamped a millisecond before the minute: the stamp the instant is
    // counted from carries milliseconds, and they must not push it a year.
    let next = next_fire("5 9 15 3 *", "UTC", MAR_15_0904_59_999);
    assert_eq!(next, Some(MAR_15_0905));
}

#[test]
fn the_expression_is_read_in_the_schedules_zone() {
    // 14:35 in Kolkata (UTC+05:30) is 09:05 UTC.
    let next = next_fire("35 14 15 3 *", "Asia/Kolkata", MAR_15_0904_30);
    assert_eq!(next, Some(MAR_15_0905));
}

#[test]
fn an_expression_or_zone_that_does_not_read_stores_nothing() {
    assert_eq!(next_fire("not cron", "UTC", MAR_15_0904_30), None);
    assert_eq!(
        next_fire("5 9 15 3 *", "Mars/Olympus", MAR_15_0904_30),
        None
    );
}

#[test]
fn dst_fall_back_never_returns_an_instant_at_or_before_after() {
    // 2026-11-01 06:00:00Z is 01:00 EST (second pass of the fall-back fold in
    // America/New_York). `*/15 * * * *` must advance to 01:15 EST (06:15Z),
    // never rewind to 01:15 EDT (05:15Z).
    let fall_back_second_pass: Timestamp = "2026-11-01T06:00:00Z".parse().unwrap_or(MAR_15_0905);
    let expected: Timestamp = "2026-11-01T06:15:00Z".parse().unwrap_or(MAR_15_0905);
    let next = next_fire("*/15 * * * *", "America/New_York", fall_back_second_pass);
    assert_eq!(next, Some(expected));
    assert!(next > Some(fall_back_second_pass));

    // Spring-forward gap: 2026-03-08 02:30 does not exist in America/New_York;
    // compatible disambiguation shifts forward to 03:30 EDT (07:30Z).
    let before_gap: Timestamp = "2026-03-08T06:00:00Z".parse().unwrap_or(MAR_15_0905);
    let expected_gap: Timestamp = "2026-03-08T07:30:00Z".parse().unwrap_or(MAR_15_0905);
    let next_gap = next_fire("30 2 8 3 *", "America/New_York", before_gap);
    assert_eq!(next_gap, Some(expected_gap));
    assert!(next_gap > Some(before_gap));
}
