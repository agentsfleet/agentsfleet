#![expect(
    clippy::expect_used,
    reason = "unit tests assert invariants by panicking"
)]
use super::*;
use af_observability::metrics::label::memory::{MemoryOpOutcome, MemoryOperation};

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
            r#"{"turn_id":"bad","user_message":"u","assistant_message":"a","shared":false,"forgotten":[]}"#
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
        log_degraded(MemoryOperation::Ingest, &err);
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
    log_degraded(MemoryOperation::Ingest, &bad);
    log_degraded(MemoryOperation::EmbedSearch, &BackendError::Timeout);

    let events = capture.events();
    let http_event = events
        .iter()
        .find(|ev| ev.field("operation") == Some("ingest"))
        .expect("ingest warning captured");
    assert_eq!(http_event.field("event"), Some("memory_backend_degraded"));
    assert_eq!(http_event.field("error_code"), Some("bad_response"));
    assert_eq!(http_event.field("http_status"), Some("404"));
    assert_eq!(http_event.field("provider_code"), Some("model_not_found"));

    let timeout_event = events
        .iter()
        .find(|ev| ev.field("operation") == Some("embed_search"))
        .expect("search warning captured");
    assert_eq!(timeout_event.field("error_code"), Some("timeout"));
    assert_eq!(timeout_event.field("http_status"), None);
    assert_eq!(timeout_event.field("provider_code"), None);
}

// Value: protects=only a reply about the turn itself gives a turn up, and a key
// turned away holds every call; fails_when=an outage or a wrong key is read as
// the turn's fault; seam=the questions the ingest worker asks of a failure.
#[test]
fn a_failure_is_final_only_when_the_turn_itself_was_refused() {
    let http = |status, provider_code| BackendError::Http {
        status,
        provider_code,
    };
    for (failure, is_final, held) in [
        (BackendError::Timeout, false, None),
        (BackendError::Unavailable("down".into()), false, None),
        (BackendError::BadResponse("bad".into()), true, None),
        (http(400, Some("context_length_exceeded")), true, None),
        (http(404, Some("model_not_found")), false, None),
        (http(500, None), false, None),
        (http(429, Some("rate_limit_exceeded")), false, None),
        (
            http(429, Some("insufficient_quota")),
            false,
            Some(Held::OutOfQuota),
        ),
        (
            http(401, Some("invalid_api_key")),
            false,
            Some(Held::KeyRefused),
        ),
        (BackendError::Unauthorized, false, Some(Held::KeyRefused)),
        (
            http(403, Some("invalid_api_key")),
            false,
            Some(Held::KeyRefused),
        ),
        // A 403 for one model or one request holds nobody else's calls.
        (http(403, Some("model_not_found")), false, None),
        (http(403, None), false, None),
        (
            http(403, Some("insufficient_quota")),
            false,
            Some(Held::OutOfQuota),
        ),
    ] {
        assert_eq!(failure.is_final(), is_final, "{failure}");
        assert_eq!(failure.held(), held, "{failure}");
        assert_eq!(failure.hold().is_some(), held.is_some(), "{failure}");
    }
}

// Value: protects=a call that was held back says which refusal holds it;
// fails_when=a refused key reads as an empty account in the log or the
// counter; seam=the held failure's own words and the degraded counter.
#[test]
fn a_held_call_names_the_refusal_that_holds_it() {
    let wait = Duration::from_secs(7);
    let refused = BackendError::CoolingDown {
        wait,
        held: Held::KeyRefused,
    };
    let empty = BackendError::CoolingDown {
        wait,
        held: Held::OutOfQuota,
    };
    assert_eq!(refused.hold(), Some(wait));
    assert_eq!(refused.held(), Some(Held::KeyRefused));
    assert_eq!(empty.held(), Some(Held::OutOfQuota));
    assert_eq!(refused.provider_code(), Some("invalid_api_key"));
    assert_eq!(empty.provider_code(), Some("insufficient_quota"));
    assert_eq!(
        refused.to_string(),
        "memory provider is left alone, because it refused the key; next try in 7 s"
    );
    assert!(empty.to_string().contains("its account is out of quota"));

    let metrics = af_observability::test_util::Capture::install();
    let family = "agentsfleet_memory_backend_degraded_total";
    let auth = [
        ("operation", "ingest"),
        ("http_status_class", "4xx"),
        ("provider_code", "auth"),
    ];
    let before = metrics.sum(family, &auth);
    let turned_away = BackendError::Http {
        status: 401,
        provider_code: Some("invalid_api_key"),
    };
    log_degraded(MemoryOperation::Ingest, &turned_away);
    assert_eq!(metrics.sum(family, &auth), before + 1);
    // A 403 that names no key holds nothing, and is still a matter of access.
    let forbidden = BackendError::Http {
        status: 403,
        provider_code: None,
    };
    log_degraded(MemoryOperation::Ingest, &forbidden);
    assert_eq!(metrics.sum(family, &auth), before + 2);
}

/// A provider that asks for fewer calls is counted as that, and holds nothing:
/// the next turn may be sent.
#[test]
fn a_provider_that_is_asked_too_often_is_counted_as_that() {
    let metrics = af_observability::test_util::Capture::install();
    let family = "agentsfleet_memory_backend_degraded_total";
    let limited = [
        ("operation", "ingest"),
        ("http_status_class", "4xx"),
        ("provider_code", "rate_limited"),
    ];
    let before = metrics.sum(family, &limited);
    let slowed = BackendError::Http {
        status: 429,
        provider_code: Some("rate_limit_exceeded"),
    };

    log_degraded(MemoryOperation::Ingest, &slowed);

    assert_eq!(metrics.sum(family, &limited), before + 1);
    assert_eq!((slowed.held(), slowed.hold()), (None, None));
}
