//! Every accessor, code, sentence, rendering and source on `afd_cron::Error`.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::test_util::error_surface::{Expect, grade};
use afd_cron::error::one_of_each_kind;

const RETRYABLE: &[&str] = &["datastore", "turn gone"];

#[test]
fn the_error_surface_holds() {
    let samples = one_of_each_kind();
    assert_eq!(
        samples.len(),
        7,
        "a kind was added or dropped without its sample"
    );
    grade(
        &samples,
        Expect {
            with_source: 6,
            distinct_codes: 3,
        },
    );
}

#[test]
fn every_sentence_is_one_of_the_declared_details() {
    let declared = [
        af_core::error::DETAIL_DATABASE_UNAVAILABLE,
        af_core::error::DETAIL_DATABASE_ERROR,
        af_core::error::DETAIL_OPERATION_FAILED,
    ];
    for (label, error) in one_of_each_kind() {
        assert!(
            declared.contains(&error.detail()),
            "{label} tells a caller `{}`, which is not a declared sentence",
            error.detail()
        );
    }
}

#[test]
fn only_the_kinds_a_retry_could_fix_are_retryable() {
    for (label, error) in one_of_each_kind() {
        assert_eq!(
            error.is_retryable(),
            RETRYABLE.contains(&label),
            "{label} decides retryability unexpectedly"
        );
    }
}

#[test]
fn an_unencodable_fire_body_answers_as_a_database_error() {
    let kinds = one_of_each_kind();
    let json = kinds
        .iter()
        .find(|(label, _)| *label == "json")
        .map(|(_, error)| error)
        .expect("the sample declares the encoding kind");

    assert_eq!(json.code(), af_core::error_code::INTERNAL_DB_QUERY);
    assert_eq!(json.detail(), af_core::error::DETAIL_DATABASE_ERROR);
}

#[tokio::test]
async fn arm_system_timer_logs_and_survives_unreachable_database() {
    let capture = af_core::test_util::trace::Capture::install();
    let store = afd_cron::TimerStore::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        af_crypto::entropy::Entropy::new(),
    );
    store
        .arm_system_timer(afd_cron::TimerType::ExpiryReaper, af_core::clock::now())
        .await;
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("event") == Some("timer_system_arm_failed")),
        "arm_system_timer must log timer_system_arm_failed on datastore failure"
    );
}

#[tokio::test]
async fn publish_wake_logs_error_code_and_reason_on_unreachable_bus() {
    let capture = af_core::test_util::trace::Capture::install();
    let bus = afd_bus::test_util::unreachable();
    afd_cron::TimerStore::publish_wake(&bus).await;
    let logged = capture
        .events()
        .into_iter()
        .find(|event| event.field("event") == Some("timer_wake_publish_failed"))
        .expect("publish_wake must log timer_wake_publish_failed on bus failure");
    assert!(
        logged
            .field("error_code")
            .is_some_and(|code| !code.is_empty()),
        "timer_wake_publish_failed must include a non-empty error_code"
    );
    assert!(
        logged
            .field("reason")
            .is_some_and(|reason| !reason.is_empty()),
        "timer_wake_publish_failed must include a non-empty reason"
    );
}
