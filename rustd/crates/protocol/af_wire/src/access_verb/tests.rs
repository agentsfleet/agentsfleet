#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use garde::Validate as _;

use super::{AccessRequest, AccessRequested};

#[test]
fn a_github_request_reads_its_scope() {
    let request: AccessRequest<'_> = serde_json::from_str(
        r#"{"fencing_token": 3, "name": "github",
            "scope": {"repositories": ["org/app"], "access": "read"}}"#,
    )
    .expect("a scoped request");

    assert_eq!(request.name.as_ref(), "github");
    request
        .validate()
        .expect("a scoped request holds its bounds");
    assert_eq!(
        request
            .scope
            .as_ref()
            .and_then(|scope| scope.get("access"))
            .and_then(serde_json::Value::as_str),
        Some("read")
    );
}

#[test]
fn an_empty_or_nul_name_is_refused() {
    for name in ["", "sen\u{0}try"] {
        let request = AccessRequest {
            fencing_token: 1,
            call_number: None,
            name: name.into(),
            scope: None,
        };
        assert!(request.validate().is_err(), "{name:?}");
    }
}

#[test]
fn a_numbered_request_uses_the_saved_call_bounds() {
    let mut request: AccessRequest<'_> =
        serde_json::from_str(r#"{"fencing_token": 7, "name": "sentry", "call_number": 1}"#)
            .expect("numbered request");
    request.validate().expect("first call number is valid");
    for number in [0, i64::MAX.unsigned_abs() + 1] {
        request.call_number = Some(number);
        assert!(request.validate().is_err(), "{number}");
    }
}

#[test]
fn a_scope_that_is_not_an_object_or_an_unknown_key_is_refused() {
    for body in [
        r#"{"fencing_token": 3, "name": "github", "scope": ["org/app"]}"#,
        r#"{"fencing_token": 3, "name": "github", "scope": "org/app"}"#,
        r#"{"fencing_token": 3, "name": "sentry", "typo": "sentry.io"}"#,
        r#"{"fencing_token": 3, "host": "docs.example"}"#,
        r#"{"name": "sentry"}"#,
    ] {
        assert!(
            serde_json::from_str::<AccessRequest<'_>>(body).is_err(),
            "{body}"
        );
    }
}

#[test]
fn a_covered_request_carries_no_card() {
    let covered: AccessRequested<'_> =
        serde_json::from_str(r#"{"state":"covered","grant_id": "g", "gate_id": null}"#)
            .expect("covered");
    assert!(covered.gate_id.is_none());
}
