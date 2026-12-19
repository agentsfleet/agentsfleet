//! The answer table's crypto row, which no datastore-free path raises.
#![expect(
    clippy::panic,
    reason = "test: an unmet precondition should fail the test loudly"
)]

use std::error::Error as _;

use af_core::error_code;

use super::{Error, detail};

/// A key that will not parse is the cheapest real `af_crypto` failure; any
/// other one lifts through the same arm.
fn crypto_failure() -> Error {
    match af_crypto::secret::Kek::from_hex("not hex") {
        Ok(_unexpected) => panic!("a non-hex key must not parse"),
        Err(source) => Error::from(source),
    }
}

/// A seal or open failure answers the fixed internal sentence: telling the
/// caller which AEAD layer failed would be an oracle on the stored bytes.
#[test]
fn a_crypto_failure_answers_the_fixed_internal_sentence_and_keeps_its_cause() {
    let error = crypto_failure();

    assert_eq!(error.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(error.detail(), detail::OPERATION_FAILED);
    assert!(!error.is_datastore_unavailable());
    assert!(!error.is_still_referenced());
    assert!(
        error.source().is_some(),
        "the operator still gets the crypto cause through the chain"
    );
}

/// A statement that failed in flight is the datastore's fault and heals on a
/// second read, though it answers as a 500 and not the outage's 503.
#[test]
fn a_statement_that_failed_in_flight_is_retryable_but_not_an_outage() {
    let dropped = super::query("read the secret")(sqlx::Error::PoolTimedOut);

    assert!(dropped.is_retryable());
    assert!(!dropped.is_datastore_unavailable());
    assert_eq!(dropped.code(), error_code::INTERNAL_DB_QUERY);
}

/// Only the two datastore kinds heal on their own; the rest are the stored
/// bytes' or the caller's.
#[test]
fn only_a_datastore_that_would_not_answer_and_a_failed_statement_are_retryable() {
    assert!(!crypto_failure().is_retryable());
    for refused in [
        super::ErrorKind::NameInvalid,
        super::ErrorKind::DataInvalid,
        super::ErrorKind::DataTooLarge,
        super::ErrorKind::NotFound,
        super::ErrorKind::NameTaken,
        super::ErrorKind::HostTaken,
        super::ErrorKind::StillReferenced,
        super::ErrorKind::ProviderRequired,
        super::ErrorKind::ProviderMustBeCustomEndpoint,
        super::ErrorKind::CustomEndpointProviderRequired,
        super::ErrorKind::ProviderNotAllowed,
        super::ErrorKind::WebhookSecretInvalid,
        super::ErrorKind::PlatformNameInvalid,
        super::ErrorKind::KindMismatch,
        super::ErrorKind::Unplaceable,
    ] {
        let label = format!("{refused:?}");
        assert!(!Error::from(refused).is_retryable(), "{label}");
    }
}

/// The outage itself is retryable too, built the way the pool raises it.
#[cfg(feature = "test-util")]
#[test]
fn a_datastore_that_would_not_answer_is_retryable_and_an_outage() {
    let Some((_label, unreachable)) = afd_db::error::one_of_each_kind()
        .into_iter()
        .find(|(label, _error)| *label == "datastore unreachable")
    else {
        panic!("the sampler holds a datastore that is unreachable");
    };
    let outage = Error::from(unreachable);

    assert!(outage.is_retryable());
    assert!(outage.is_datastore_unavailable());
}

#[test]
fn every_vault_error_kind_answers_its_code_and_detail() {
    let cases = [
        (
            super::ErrorKind::NameInvalid,
            error_code::INVALID_REQUEST,
            detail::NAME_REQUIRED,
        ),
        (
            super::ErrorKind::DataInvalid,
            error_code::VAULT_DATA_INVALID,
            detail::DATA_REQUIRED,
        ),
        (
            super::ErrorKind::DataTooLarge,
            error_code::VAULT_DATA_TOO_LARGE,
            detail::DATA_TOO_LARGE,
        ),
        (
            super::ErrorKind::NotFound,
            error_code::SECRET_NOT_FOUND,
            detail::NOT_FOUND,
        ),
        (
            super::ErrorKind::NameTaken,
            error_code::SECRET_NAME_TAKEN,
            detail::NAME_TAKEN,
        ),
        (
            super::ErrorKind::HostTaken,
            error_code::SECRET_HOST_TAKEN,
            detail::HOST_TAKEN,
        ),
        (
            super::ErrorKind::StillReferenced,
            error_code::SECRET_REFERENCED_BY_MODEL_ENTRIES,
            detail::STILL_REFERENCED,
        ),
        (
            super::ErrorKind::ProviderRequired,
            error_code::VAULT_DATA_INVALID,
            detail::PROVIDER_REQUIRED,
        ),
        (
            super::ErrorKind::ProviderMustBeCustomEndpoint,
            error_code::VAULT_DATA_INVALID,
            detail::PROVIDER_MUST_BE_CUSTOM_ENDPOINT,
        ),
        (
            super::ErrorKind::CustomEndpointProviderRequired,
            error_code::VAULT_DATA_INVALID,
            detail::CUSTOM_ENDPOINT_PROVIDER_REQUIRED,
        ),
        (
            super::ErrorKind::ProviderNotAllowed,
            error_code::VAULT_DATA_INVALID,
            detail::PROVIDER_NOT_ALLOWED,
        ),
        (
            super::ErrorKind::WebhookSecretInvalid,
            error_code::VAULT_DATA_INVALID,
            detail::WEBHOOK_SECRET_INVALID,
        ),
        (
            super::ErrorKind::PlatformNameInvalid,
            error_code::INVALID_REQUEST,
            detail::PLATFORM_NAME_INVALID,
        ),
        (
            super::ErrorKind::KindMismatch,
            error_code::VAULT_DATA_INVALID,
            detail::KIND_MISMATCH,
        ),
        (
            super::ErrorKind::Unplaceable,
            error_code::VAULT_DATA_INVALID,
            detail::UNPLACEABLE,
        ),
    ];
    for (kind, expected_code, expected_detail) in cases {
        let error = Error::from(kind);
        assert_eq!(error.code(), expected_code);
        assert_eq!(error.detail(), expected_detail);
    }
    assert!(Error::from(super::ErrorKind::HostTaken).is_host_taken());
    assert!(Error::from(super::ErrorKind::KindMismatch).is_kind_mismatch());
}
