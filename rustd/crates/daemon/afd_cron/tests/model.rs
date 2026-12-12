//! Stored schedule vocabularies and schedule caps invariants.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_cron::model::DEFAULT_TIMEZONE;
use afd_cron::{CancelCondition, DesiredStatus, ScheduleCaps, Source, TimerType, validate};

const SOURCES: &[(Source, &str)] = &[(Source::Api, "api"), (Source::Fleet, "fleet")];
const INTENTS: &[(DesiredStatus, &str)] = &[
    (DesiredStatus::Active, "active"),
    (DesiredStatus::Paused, "paused"),
];
const UNKNOWN: &str = "quiesced";

#[test]
fn every_source_is_declared_and_spelled_as_this_table_says() {
    for (source, word) in SOURCES {
        match source {
            Source::Api | Source::Fleet => {}
        }
        assert!(Source::ALL.contains(source));
        assert_eq!(source.as_str(), *word);
    }
    assert_eq!(Source::ALL.len(), SOURCES.len());
}

#[test]
fn every_intent_is_declared_and_spelled_as_this_table_says() {
    for (intent, word) in INTENTS {
        match intent {
            DesiredStatus::Active | DesiredStatus::Paused => {}
        }
        assert!(DesiredStatus::ALL.contains(intent));
        assert_eq!(intent.as_str(), *word);
    }
    assert_eq!(DesiredStatus::ALL.len(), INTENTS.len());
}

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
fn a_paused_flag_names_paused_or_active() {
    assert_eq!(DesiredStatus::of_paused(true), DesiredStatus::Paused);
    assert_eq!(DesiredStatus::of_paused(false), DesiredStatus::Active);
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

#[test]
fn schedule_caps_enforce_page_bound_and_ordering() {
    assert_eq!(
        ScheduleCaps::default(),
        ScheduleCaps {
            max_fleet_authored_per_fleet: 16,
            max_total_per_fleet: 64,
        }
    );
    assert!(ScheduleCaps::new(16, 64).is_some());
    assert!(ScheduleCaps::new(100, 100).is_some());
    assert!(ScheduleCaps::new(0, 64).is_none());
    assert!(ScheduleCaps::new(16, 0).is_none());
    assert!(ScheduleCaps::new(17, 16).is_none());
    assert!(ScheduleCaps::new(16, 101).is_none());
}

#[test]
fn timer_types_and_cancel_conditions_cover_all_variants_and_unknowns() {
    assert_eq!(TimerType::parse("unknown_timer_kind"), None);
    assert_eq!(CancelCondition::parse("unknown_cancel_kind"), None);
    assert_eq!(
        TimerType::HeadRefreshRetry.metric_label(),
        af_observability::metrics::label::scheduler::TimerType::HeadRefreshRetry
    );
    assert_eq!(TimerType::OneShot.system_recheck_interval(), None);
    assert_eq!(TimerType::Cron.system_recheck_interval(), None);
    assert_eq!(TimerType::ExpiryReaper.system_recheck_interval(), None);
    assert_eq!(TimerType::ApprovalSweep.system_recheck_interval(), None);
    assert_eq!(TimerType::HeadRefreshRetry.system_recheck_interval(), None);
    assert_eq!(
        TimerType::WaitRecheck.system_recheck_interval(),
        Some(std::time::Duration::from_secs(30))
    );
}
