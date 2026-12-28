//! What a steer request's declared bounds refuse, and that it refuses a field
//! it does not read.
//!
//! Each length rule is checked at its exact limit and one unit past it.
//! A steer adds one rule no length expresses: neither its message nor its
//! operation id may hold NUL, because Postgres cannot store one, and a value
//! accepted here that the database then refuses is a 202 that never runs.

use std::borrow::Cow;

use af_validate::TEXT_MAX_CHARS;
use af_wire::turn::{OPERATION_ID_MAX_BYTES, SteerAccepted, SteerRequest};
use garde::Validate as _;

/// A string of exactly `bytes` ASCII characters.
///
/// ASCII deliberately: `garde(length(bytes, ...))` counts BYTES, so building
/// the probe from multi-byte characters would make the boundary arithmetic a
/// second thing to get right and a failure ambiguous between the two.
fn of_len(bytes: usize) -> String {
    "a".repeat(bytes)
}

/// A steer message is bounded by the text ceiling, counted in characters, and
/// its optional operation id is bounded only when present.
///
/// `garde(inner(...))` is the arm that makes `None` legal while a present value
/// is still held to its bounds — the distinction a hand-written check gets
/// wrong by rejecting absence.
#[test]
fn a_steer_request_bounds_its_message_and_its_optional_operation_id() {
    let at_limit = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Owned(of_len(TEXT_MAX_CHARS)),
        operation_id: Some(Cow::Owned(of_len(OPERATION_ID_MAX_BYTES))),
        upload_ids: Vec::new(),
    };
    assert!(at_limit.validate().is_ok(), "a steer at its limits");

    let wide_at_limit = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Owned("é".repeat(TEXT_MAX_CHARS)),
        operation_id: None,
        upload_ids: Vec::new(),
    };
    assert!(
        wide_at_limit.validate().is_ok(),
        "the ceiling counts characters, not bytes"
    );

    let absent_id = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed("restart the run"),
        operation_id: None,
        upload_ids: Vec::new(),
    };
    assert!(absent_id.validate().is_ok(), "an absent operation id");

    let long_message = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Owned(of_len(TEXT_MAX_CHARS + 1)),
        operation_id: None,
        upload_ids: Vec::new(),
    };
    assert!(long_message.validate().is_err(), "a message past its cap");

    let empty_message = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed(""),
        operation_id: None,
        upload_ids: Vec::new(),
    };
    assert!(
        empty_message.validate().is_ok(),
        "empty message is valid at the wire layer for file-carrying sends"
    );

    let long_id = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed("restart the run"),
        operation_id: Some(Cow::Owned(of_len(OPERATION_ID_MAX_BYTES + 1))),
        upload_ids: Vec::new(),
    };
    assert!(long_id.validate().is_err(), "an operation id past its cap");

    let empty_id = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed("restart the run"),
        operation_id: Some(Cow::Borrowed("")),
        upload_ids: Vec::new(),
    };
    assert!(empty_id.validate().is_err(), "a present but empty id");

    let nul_id = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed("restart the run"),
        operation_id: Some(Cow::Borrowed("op\u{0}1")),
        upload_ids: Vec::new(),
    };
    assert!(nul_id.validate().is_err(), "an id holding NUL");

    let valid_uploads = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed(""),
        operation_id: None,
        upload_ids: vec!["019a0000-0000-7000-8000-000000000001".to_owned()],
    };
    assert!(
        valid_uploads.validate().is_ok(),
        "a valid UUIDv7 upload_ids list passes wire validation"
    );

    for bad_upload in [
        "",
        "not-a-uuid",
        "019a0000-0000-4000-8000-000000000001",
        "019a0000-0000-7000-0000-000000000001",
    ] {
        let invalid = SteerRequest {
            reply_to_fleet_id: None,
            message: Cow::Borrowed("retry"),
            operation_id: None,
            upload_ids: vec![bad_upload.to_owned()],
        };
        assert!(
            invalid.validate().is_err(),
            "{bad_upload:?} must be refused as upload_id"
        );
    }
}

/// A message holding NUL is refused wherever it sits, and one without is not.
///
/// The length rule alone accepted it, so the run's `jsonb` cast was the first
/// thing to object, after the caller had been answered 202.
#[test]
fn test_steer_message_holding_nul_is_refused() {
    for message in ["\u{0}", "ship\u{0}it", "ship it\u{0}"] {
        let holding = SteerRequest {
            reply_to_fleet_id: None,
            message: Cow::Borrowed(message),
            operation_id: None,
            upload_ids: Vec::new(),
        };
        assert!(holding.validate().is_err(), "{message:?} holds NUL");
    }
    let clean = SteerRequest {
        reply_to_fleet_id: None,
        message: Cow::Borrowed("ship it \u{2728}"),
        operation_id: None,
        upload_ids: Vec::new(),
    };
    assert!(clean.validate().is_ok(), "a message without NUL");
}

/// The steer's answer tolerates a field this build does not know, unlike the
/// request: a reply a newer daemon extends must still parse in an older client.
#[test]
#[expect(clippy::expect_used, reason = "the test inspects a JSON document")]
fn test_steer_answer_tolerates_new_fields() {
    let answer = r#"{"status":"accepted","turn_id":"1790573387481-566","replayed":false,"disposition":"started","added_later":1}"#;
    let parsed: SteerAccepted<'_> =
        serde_json::from_str(answer).expect("an extended answer parses");
    assert_eq!(parsed.turn_id, "1790573387481-566");
    assert!(!parsed.replayed);

    let request = r#"{"message":"ship it","added_later":1}"#;
    assert!(
        serde_json::from_str::<SteerRequest<'_>>(request).is_err(),
        "the request still refuses a field it does not read",
    );
}
