//! Error projections preserve actionable meaning without exposing private context.
#![expect(clippy::expect_used, reason = "fixture refusals fail the proof loudly")]

use super::{Error, ErrorKind, detail};
use af_core::error_code;
use af_core::id::Uuid7;
use std::error::Error as _;

// Value: protects=public status and recovery fields agree for lifecycle refusals;
// fails_when=a missing fleet, stale policy, duplicate name or uncertain call loses its action;
// why_new=service tests do not read every public error projection;
// seam=none; no_claim=HTTP handler mapping.
#[test]
fn lifecycle_errors_expose_only_bounded_codes_and_recovery_states() {
    for (kind, code, state) in [
        (ErrorKind::NotFound, error_code::AGENTSFLEET_NOT_FOUND, None),
        (ErrorKind::Gone, error_code::FLEET_GONE, None),
        (
            ErrorKind::Replay,
            error_code::FLEET_REPLAY,
            Some("accepted"),
        ),
        (ErrorKind::Hidden, error_code::AUTH_FORBIDDEN, None),
        (
            ErrorKind::NameExists,
            error_code::AGENTSFLEET_NAME_EXISTS,
            Some("name_exists"),
        ),
        (
            ErrorKind::Model,
            error_code::FLEET_MODEL,
            Some("unavailable"),
        ),
        (
            ErrorKind::Precondition,
            error_code::FLEET_PRECONDITION,
            None,
        ),
        (
            ErrorKind::ImageModel {
                model: "chat-only".to_owned(),
            },
            error_code::MESSAGE_IMAGE_UNSUPPORTED,
            None,
        ),
    ] {
        let error = Error::from(kind);
        assert_eq!(error.code(), code);
        assert_eq!(error.current_state(), state);
        assert_eq!(error.detail(), af_core::problem::Problem::of(code).title());
        assert_eq!(error.etag(), None);
        assert!(!error.is_datastore_unavailable());
    }
}

// Value: protects=wrapped subsystem failures keep their codes and causes;
// fails_when=a fleet change flattens turn/approval errors into a generic refusal;
// why_new=happy-path services never produce every subsystem failure;
// seam=existing subsystem failure fixtures; no_claim=live datastore outages.
#[test]
fn subsystem_failures_retain_their_original_classification_and_typed_cause() {
    let mut samples: Vec<(Error, error_code::ErrorCode)> = Vec::new();
    for (_, source) in afd_turns::error::one_of_each_kind() {
        let code = source.code();
        samples.push((source.into(), code));
    }
    for (_, source) in afd_approval::error::one_of_each_kind() {
        let code = source.code();
        samples.push((source.into(), code));
    }
    for (error, code) in samples {
        assert_eq!(error.code(), code);
        assert!(error.source().is_some());
        assert_eq!(error.current_state(), None);
    }
}

// Value: protects=local identity/entropy failures are internal errors with retained causes;
// fails_when=a malformed internal identifier or crypto configuration looks like user input;
// why_new=successful fixtures cannot produce these failures;
// seam=the real public identifier/key parsers; no_claim=OS entropy exhaustion.
#[test]
fn identity_and_entropy_failures_keep_internal_classification() {
    let identifier = Uuid7::parse("invalid").expect_err("invalid identifier");
    let entropy = af_crypto::secret::Kek::from_hex("invalid").expect_err("invalid encryption key");
    for error in [Error::from(identifier), Error::from(entropy)] {
        assert_eq!(error.code(), error_code::INTERNAL_OPERATION_FAILED);
        assert!(error.source().is_some());
        assert_eq!(error.current_state(), None);
    }
}

#[test]
fn credential_refusals_preserve_the_vault_code_and_original_cause() {
    let vault = afd_vault::SecretName::parse("").expect_err("empty secret name");
    let source = afd_credential::Error::from(vault);
    let code = source.code();
    let error = Error::from(source);
    assert_eq!(error.code(), code);
    assert_eq!(error.current_state(), None);
    assert!(
        error
            .source()
            .expect("credential cause")
            .is::<afd_credential::Error>()
    );
}

#[test]
fn an_archived_fleet_answers_its_own_sentence_and_names_its_state() {
    let error = Error::from(ErrorKind::Archived);
    assert_eq!(
        (error.code(), error.detail()),
        (error_code::AGENTSFLEET_ARCHIVED, detail::ARCHIVED)
    );
    assert_eq!(error.current_state(), Some("archived"));
    assert_eq!(error.etag(), None);
    assert!(!error.is_datastore_unavailable());
}

#[test]
fn only_a_refused_image_names_the_model_that_cannot_receive_it() {
    let refused = Error::from(ErrorKind::ImageModel {
        model: "chat-only".to_owned(),
    });
    assert_eq!(refused.image_model(), Some("chat-only"));
    assert_eq!(Error::from(ErrorKind::Model).image_model(), None);
    assert_eq!(Error::from(ErrorKind::Archived).image_model(), None);
}

#[test]
fn a_trigger_refusal_keeps_the_code_and_sentence_its_own_crate_chose() {
    let samples = afd_ingress::error::one_of_each_kind();
    assert!(!samples.is_empty(), "the trigger store declares its kinds");
    for (label, source) in samples {
        let (code, sentence) = (source.code(), source.detail());
        let error = Error::from(source);
        assert_eq!(error.code(), code, "{label}");
        assert_eq!(error.detail(), sentence, "{label}");
        assert!(error.source().is_some(), "{label}");
        assert_eq!(error.current_state(), None, "{label}");
    }
}
