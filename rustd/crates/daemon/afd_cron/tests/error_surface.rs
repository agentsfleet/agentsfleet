//! Every accessor, code, sentence, rendering and source on `afd_cron::Error`.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::test_util::error_surface::{Expect, grade};
use afd_cron::error::one_of_each_kind;

const RETRYABLE: &[&str] = &["datastore"];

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
