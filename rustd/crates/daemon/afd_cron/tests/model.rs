//! Stored schedule vocabularies and schedule caps invariants.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_cron::model::DEFAULT_TIMEZONE;
use afd_cron::{DesiredStatus, Source, validate};

const SOURCES: &[(Source, &str)] = &[(Source::Api, "api"), (Source::Fleet, "fleet")];
const INTENTS: &[(DesiredStatus, &str)] = &[
    (DesiredStatus::Active, "active"),
    (DesiredStatus::Paused, "paused"),
];
const UNKNOWN: &str = "quiesced";

#[test]
fn a_stored_word_reads_back_as_the_variant_that_wrote_it() {
    for (source, word) in SOURCES {
        assert_eq!(Source::parse(word), Some(*source));
    }
    for (intent, word) in INTENTS {
        assert_eq!(DesiredStatus::parse(word), Some(*intent));
    }
}

#[test]
fn a_word_this_build_does_not_know_parses_as_nothing() {
    assert_eq!(Source::parse(UNKNOWN), None);
    assert_eq!(Source::parse("trigger"), None);
    assert_eq!(DesiredStatus::parse(UNKNOWN), None);
    assert_eq!(DesiredStatus::parse("deleting"), None);
    assert_eq!(DesiredStatus::parse("ACTIVE"), None);
    assert_eq!(DesiredStatus::parse(""), None);
}

#[test]
fn only_an_active_schedule_fires() {
    for (intent, word) in INTENTS {
        assert_eq!(
            intent.fires(),
            *intent == DesiredStatus::Active,
            "`{word}` decides the wrong way about waking a fleet"
        );
    }
}

#[test]
fn the_default_timezone_is_one_this_daemon_would_accept() {
    validate::Fields {
        timezone: Some(DEFAULT_TIMEZONE),
        ..validate::Fields::default()
    }
    .check()
    .expect("the default zone must pass validation");
}

#[test]
fn a_fire_names_its_schedule_under_the_cron_prefix() {
    let schedule =
        af_core::id::Uuid7::parse("0199a0b0-0000-7000-8000-0000000000aa").expect("a canonical id");
    assert_eq!(
        afd_cron::schedule_actor(&schedule),
        "cron:0199a0b0-0000-7000-8000-0000000000aa"
    );
}
