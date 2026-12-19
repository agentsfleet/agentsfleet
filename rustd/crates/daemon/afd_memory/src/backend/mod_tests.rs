#![expect(
    clippy::expect_used,
    reason = "unit tests assert invariants by panicking"
)]
use super::*;

#[test]
fn should_scrub_secrets_before_backend_ingest() {
    let secret_val = "live-secret-token-xyz-987654";
    let scrub = Scrub::of([("stripe_key".to_owned(), secret_val)]).expect("scrub builds");
    let turn_id = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid7");
    let scrubbed = ScrubbedTurn::scrub(
        turn_id,
        &scrub,
        format!("Please rotate key {secret_val} in staging."),
        format!("Rotated {secret_val} and updated eu-west."),
        false,
    );
    assert!(!scrubbed.user_message().contains(secret_val));
    assert!(!scrubbed.assistant_message().contains(secret_val));
    assert!(scrubbed.user_message().contains("«secret:stripe_key»"));
    assert!(scrubbed.assistant_message().contains("«secret:stripe_key»"));

    let wire = scrubbed.to_persisted_json().expect("serializes");
    assert!(!wire.contains(secret_val));
    let roundtrip = ScrubbedTurn::from_persisted_json(&wire).expect("deserializes");
    assert_eq!(roundtrip.user_message(), scrubbed.user_message());
    assert_eq!(roundtrip.assistant_message(), scrubbed.assistant_message());
    assert_eq!(ScrubbedTurn::from_persisted_json("not-json").ok(), None);
    assert_eq!(
        ScrubbedTurn::from_persisted_json(
            r#"{"turn_id":"bad","user_message":"u","assistant_message":"a","shared":false}"#
        )
        .ok(),
        None
    );
}

#[test]
fn backend_error_codes_retryability_and_metric_outcomes() {
    for (err, code, retryable, metric_outcome) in [
        (
            BackendError::Timeout,
            "timeout",
            true,
            MemoryOpOutcome::Timeout,
        ),
        (
            BackendError::Unavailable("down".into()),
            "unavailable",
            true,
            MemoryOpOutcome::Unavailable,
        ),
        (
            BackendError::Unauthorized,
            "unauthorized",
            false,
            MemoryOpOutcome::Unauthorized,
        ),
        (
            BackendError::BadResponse("bad".into()),
            "bad_response",
            false,
            MemoryOpOutcome::BadResponse,
        ),
    ] {
        assert_eq!(err.code(), code);
        assert_eq!(err.is_retryable(), retryable);
        assert_eq!(err.metric_outcome(), metric_outcome);
        assert_ne!(err.to_string(), "");
        log_degraded("unit_test", &err);
    }
}

#[test]
fn backend_error_extracts_bounded_http_status_and_allowlisted_provider_code() {
    let bad = BackendError::Http {
        status: 404,
        provider_code: Some("model_not_found"),
    };
    assert_eq!(bad.code(), "bad_response");
    assert!(!bad.is_retryable());
    assert_eq!(bad.metric_outcome(), MemoryOpOutcome::BadResponse);
    assert_eq!(bad.http_status(), Some(404));
    assert_eq!(bad.provider_code(), Some("model_not_found"));
    assert_eq!(bad.to_string(), "memory backend HTTP 404 (model_not_found)");

    let rate_limited = BackendError::Http {
        status: 429,
        provider_code: Some("rate_limit_exceeded"),
    };
    assert_eq!(rate_limited.code(), "unavailable");
    assert!(rate_limited.is_retryable());
    assert_eq!(rate_limited.metric_outcome(), MemoryOpOutcome::Unavailable);
    assert_eq!(rate_limited.http_status(), Some(429));
    assert_eq!(rate_limited.provider_code(), Some("rate_limit_exceeded"));

    let unauth = BackendError::Http {
        status: 401,
        provider_code: Some("invalid_api_key"),
    };
    assert_eq!(unauth.code(), "unauthorized");
    assert!(!unauth.is_retryable());
    assert_eq!(unauth.metric_outcome(), MemoryOpOutcome::Unauthorized);
    assert_eq!(unauth.http_status(), Some(401));
    assert_eq!(unauth.provider_code(), Some("invalid_api_key"));

    let unknown = BackendError::Http {
        status: 400,
        provider_code: None,
    };
    assert_eq!(unknown.http_status(), Some(400));
    assert_eq!(unknown.provider_code(), None);
    assert_eq!(unknown.to_string(), "memory backend HTTP 400");

    assert_eq!(BackendError::Unauthorized.http_status(), None);
    assert_eq!(BackendError::Unauthorized.provider_code(), None);
    assert_eq!(BackendError::Timeout.http_status(), None);
    assert_eq!(BackendError::Timeout.provider_code(), None);
}

#[test]
fn log_degraded_emits_bounded_http_status_and_provider_code_fields() {
    let capture = af_core::test_util::trace::Capture::install();
    let bad = BackendError::Http {
        status: 404,
        provider_code: Some("model_not_found"),
    };
    log_degraded("ingest", &bad);
    log_degraded("search", &BackendError::Timeout);

    let events = capture.events();
    let http_event = events
        .iter()
        .find(|ev| ev.field("operation") == Some("ingest"))
        .expect("ingest warning captured");
    assert_eq!(http_event.field("event"), Some("memory_backend_degraded"));
    assert_eq!(http_event.field("error_code"), Some("UZ-MEM-003"));
    assert_eq!(http_event.field("backend_error"), Some("bad_response"));
    assert_eq!(http_event.field("http_status"), Some("404"));
    assert_eq!(http_event.field("provider_code"), Some("model_not_found"));

    let timeout_event = events
        .iter()
        .find(|ev| ev.field("operation") == Some("search"))
        .expect("search warning captured");
    assert_eq!(timeout_event.field("error_code"), Some("UZ-MEM-003"));
    assert_eq!(timeout_event.field("backend_error"), Some("timeout"));
    assert_eq!(timeout_event.field("http_status"), None);
    assert_eq!(timeout_event.field("provider_code"), None);
}
