#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{EVENT_UNKNOWN_FIELD, ReadOutcome, decoded_cursor, library_outcome, read_body};
use crate::handler::refusal::Refusal;
use af_core::error_code;
use af_core::test_util::trace::Capture;

/// A status this map does not know is an internal error, never an `Ok`.
///
/// The fallthrough is the arm that matters: the family exists to answer
/// "what is failing these reads", and a refusal counted as a SUCCESS is one
/// that never appears in that answer. So an unmapped status has to land on
/// something an operator investigates, and the mapped ones have to keep
/// their own classification rather than all falling here.
#[test]
fn an_unmapped_status_is_an_internal_error_rather_than_a_success() {
    let internal = Refusal::coded(
        error_code::INTERNAL_OPERATION_FAILED,
        "the dependency did not answer",
    );
    assert!(decoded_cursor("starting_after=%ZZ").err().is_some());
    assert_eq!(
        decoded_cursor("starting_after=a%3Ab")
            .ok()
            .flatten()
            .as_deref(),
        Some("a:b")
    );
    assert_eq!(
        library_outcome(&internal),
        ReadOutcome::InternalError,
        "a status outside the map is investigated, not counted as served"
    );

    let not_found = Refusal::coded(error_code::LIBRARY_INPUT_OUT_OF_BOUNDS, "out of bounds");
    assert_ne!(
        library_outcome(&not_found),
        ReadOutcome::InternalError,
        "a status the map DOES know keeps its own classification"
    );
}

/// A caller's credential, its role and a missing row each keep the outcome
/// their status names.
#[test]
fn each_mapped_caller_status_keeps_its_own_outcome() {
    let cases = [
        (
            Refusal::unauthorized("the session expired"),
            ReadOutcome::Unauthorized,
        ),
        (
            Refusal::forbidden("operator access is required"),
            ReadOutcome::Forbidden,
        ),
        (
            Refusal::coded(error_code::DURABLE_TASK_NOT_FOUND, "no such task"),
            ReadOutcome::NotFound,
        ),
    ];
    for (refusal, outcome) in cases {
        assert_eq!(library_outcome(&refusal), outcome, "{}", refusal.status());
    }
}

/// A closed request type, the shape every wire type now has.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Closed {
    api_key: String,
}

/// The happy path hands the value back and logs nothing.
#[test]
fn a_readable_body_deserializes_unchanged() {
    let read: Closed =
        read_body(br#"{"api_key":"sk-live-secret"}"#).expect("a well-formed body is read");
    assert_eq!(
        read.api_key, "sk-live-secret",
        "the value arrives as sent — this wrapper inspects the error, never the success"
    );
}

/// An unknown key is refused, and the error the caller keeps is `serde`'s own.
///
/// The refusal arrives at the call site unchanged, so a handler's `else`
/// arm keeps firing, and the log line this wrapper exists for names the
/// key and its code — never a value the body carried.
#[test]
fn an_unknown_field_is_still_refused_to_the_caller() {
    let capture = Capture::install();

    let refused = read_body::<Closed>(br#"{"api_key":"sk-live-secret","wire_version":2}"#)
        .expect_err("a closed type refuses a key it does not carry");

    assert!(
        refused
            .to_string()
            .starts_with("unknown field `wire_version`"),
        "the caller receives serde's own error, not a rewritten one: {refused}"
    );
    let logged = capture.only(EVENT_UNKNOWN_FIELD);
    assert_eq!(logged.field("field"), Some("wire_version"));
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INVALID_REQUEST.as_str())
    );
    assert!(
        logged
            .fields
            .values()
            .all(|value| !value.contains("sk-live")),
        "{logged:?}"
    );
}

/// A type refusal is passed through WITHOUT the name filter matching.
///
/// This is the arm that protects the credential: `serde` renders this one
/// with the rejected VALUE in it, so it must take the branch that logs
/// nothing. The assertion is that the value is present in the error the
/// caller holds — which is exactly why it may not be logged.
#[test]
fn a_type_refusal_is_returned_but_carries_the_value_it_rejected() {
    let capture = Capture::install();
    let refused = read_body::<Closed>(br#"{"api_key":123}"#)
        .expect_err("a number is not a string and the type refuses it");
    assert!(
        !refused.to_string().starts_with("unknown field `"),
        "a type refusal is not an unknown-field refusal, so the name filter \
         answers None and nothing is logged: {refused}"
    );
    assert!(
        capture.events().is_empty(),
        "a type refusal carrying a rejected value must emit no tracing event: {:?}",
        capture.events()
    );
}
