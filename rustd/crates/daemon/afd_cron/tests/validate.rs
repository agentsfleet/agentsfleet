//! What a schedule's three authored fields are allowed to say.
//!
//! Every case here is pure: a string in, a verdict out, no datastore and no
//! upstream. That is the whole point of the tier — the refusals a person meets
//! when they mistype a cron expression are the ones this daemon can prove
//! without Postgres being up.
//!
//! # Why the expression guard is narrower than the parser
//!
//! [`Fields::check`] runs the parser first and then narrows what it accepted.
//! The narrowing is deliberate and is what most of this file is about: an
//! expression the parser reads happily but this daemon would register into a
//! schedule that never fires is refused at create time, where an author can see
//! it, rather than at three in the morning when nothing happened.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_fleet_runtime::config::{CronSchedule, check_schedule};
use af_validate::TEXT_MAX_CHARS;
use afd_cron::validate::{Fields, Invalid};

/// A five-field expression with nothing exotic in it.
const EVERY_MINUTE: &str = "* * * * *";

/// The expression alone, as a patch that changes only it sends.
fn cron(expression: &str) -> Result<(), Invalid> {
    Fields {
        expression: Some(expression),
        ..Fields::default()
    }
    .check()
}

/// The zone alone.
fn timezone(zone: &str) -> Result<(), Invalid> {
    Fields {
        timezone: Some(zone),
        ..Fields::default()
    }
    .check()
}

/// The message alone.
fn message(text: &str) -> Result<(), Invalid> {
    Fields {
        message: Some(text),
        ..Fields::default()
    }
    .check()
}

/// The paths a refused set of fields was reported under, or none.
fn reported(fields: Fields<'_>) -> Vec<String> {
    garde::Unvalidated::new(fields)
        .validate()
        .err()
        .map_or_default(|report| {
            report
                .iter()
                .map(|(path, _error)| path.to_string())
                .collect()
        })
}

/// Field bounds run before field readers: oversized timezones never reach the
/// filesystem lookup, while a long expression inside the bound is judged by the
/// parser rather than a length check.
#[test]
fn garde_bounds_gate_the_field_readers() {
    let long_expr = "0".repeat(200);
    let over_zone = "A".repeat(TEXT_MAX_CHARS + 1);
    let over_msg = "確".repeat(TEXT_MAX_CHARS + 1);

    let cases = [
        (
            "long cron expression",
            Fields {
                expression: Some(&long_expr),
                ..Fields::default()
            },
            vec![],
            Err(Invalid::Cron),
        ),
        (
            "empty cron expression",
            Fields {
                expression: Some(""),
                ..Fields::default()
            },
            vec!["expression".to_owned()],
            Err(Invalid::Cron),
        ),
        (
            "oversized timezone",
            Fields {
                timezone: Some(&over_zone),
                ..Fields::default()
            },
            vec!["timezone".to_owned()],
            Err(Invalid::Timezone),
        ),
        (
            "oversized message",
            Fields {
                message: Some(&over_msg),
                ..Fields::default()
            },
            vec!["message".to_owned()],
            Err(Invalid::MessageTooLong),
        ),
    ];

    for (label, fields, paths, verdict) in cases {
        assert_eq!(reported(fields), paths, "{label}");
        assert_eq!(fields.check(), verdict, "{label}");
    }
}

/// Ordinary five-field expressions are admitted; aliases, named fields, zero or
/// oversized steps, backwards ranges and empty/invalid strings are refused,
/// matching the fleet runtime's own `check_schedule` on every non-empty input.
#[test]
fn cron_expressions_match_fleet_runtime_and_refuse_unregistered_shapes() {
    let cases = [
        (EVERY_MINUTE, Ok(())),
        ("0 9 * * *", Ok(())),
        ("0 9 * * 1", Ok(())),
        ("*/15 * * * *", Ok(())),
        ("*/60 * * * *", Ok(())),
        ("0 0 1-15 * *", Ok(())),
        ("0 0 5-5 * *", Ok(())),
        ("", Err(Invalid::Cron)),
        ("nonsense", Err(Invalid::Cron)),
        ("61 * * * *", Err(Invalid::Cron)),
        ("@daily", Err(Invalid::Cron)),
        ("@hourly", Err(Invalid::Cron)),
        ("@weekly", Err(Invalid::Cron)),
        ("@monthly", Err(Invalid::Cron)),
        ("@yearly", Err(Invalid::Cron)),
        ("0 0 * * MON", Err(Invalid::Cron)),
        ("0 0 * JAN *", Err(Invalid::Cron)),
        ("0 0 * * SUN-SAT", Err(Invalid::Cron)),
        ("*/0 * * * *", Err(Invalid::Cron)),
        ("*/61 * * * *", Err(Invalid::Cron)),
        ("* */25 * * *", Err(Invalid::Cron)),
        ("0 0 15-1 * *", Err(Invalid::Cron)),
    ];

    for (expression, expected) in cases {
        assert_eq!(cron(expression), expected, "`{expression}`");
        if !expression.is_empty() {
            let proved = garde::Unvalidated::new(CronSchedule { expression })
                .validate()
                .expect("every non-empty expression here is inside the bound");
            assert_eq!(
                check_schedule(&proved).is_ok(),
                expected.is_ok(),
                "fleet runtime parity on `{expression}`"
            );
        }
    }
}

/// Zones defined by the system timezone database are accepted; unknown names,
/// empty strings and path traversals are refused before lookup.
#[test]
fn timezones_resolve_against_database_and_block_traversals() {
    for (zone, expected) in [
        ("UTC", Ok(())),
        ("America/New_York", Ok(())),
        ("Europe/London", Ok(())),
        ("Asia/Kolkata", Ok(())),
        ("Foo/Bar", Err(Invalid::Timezone)),
        ("", Err(Invalid::Timezone)),
        ("../etc/passwd", Err(Invalid::Timezone)),
        ("America/../../etc/passwd", Err(Invalid::Timezone)),
        ("..", Err(Invalid::Timezone)),
    ] {
        assert_eq!(timezone(zone), expected, "`{zone}`");
    }
}

/// Messages must carry non-whitespace text of at most `TEXT_MAX_CHARS` characters,
/// with over-cap text reporting `Invalid::MessageTooLong` rather than empty.
#[test]
fn messages_require_content_and_enforce_the_length_cap() {
    let at_cap = "確".repeat(TEXT_MAX_CHARS);
    let over = "確".repeat(TEXT_MAX_CHARS + 1);

    for (label, text, expected) in [
        ("ordinary", "Check the deploy.", Ok(())),
        ("at cap", at_cap.as_str(), Ok(())),
        ("empty", "", Err(Invalid::Message)),
        ("spaces", "   ", Err(Invalid::Message)),
        ("tab", "\t", Err(Invalid::Message)),
        ("newline", "\n", Err(Invalid::Message)),
        ("mixed whitespace", " \t\n ", Err(Invalid::Message)),
        ("one past cap", over.as_str(), Err(Invalid::MessageTooLong)),
    ] {
        assert_eq!(message(text), expected, "{label}");
    }
    assert_eq!(
        Invalid::MessageTooLong.detail(),
        af_validate::TEXT_TOO_LONG,
        "the caller reads how long a message may be"
    );
}
