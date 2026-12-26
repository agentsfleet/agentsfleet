//! A wire failure names what failed and keeps its typed cause, and the
//! predicates an embedder classifies it by read through rig's wrapping.

use std::error::Error as _;

use rig_core::ProviderError;
use rig_core::http_client as rig_http;

use super::{Error, ErrorKind, Failure};
use crate::wire::transport::SendError;

/// rig's failure for a transport failure `source`.
fn through_rig(source: impl std::error::Error + Send + Sync + 'static) -> ProviderError {
    ProviderError::from_transport_error(rig_http::Error::permanent(source))
}

#[test]
fn provider_failures_keep_their_classification_and_size_identity() {
    for kind in [ErrorKind::ReplyTooLarge, ErrorKind::StreamDeadline] {
        let size_failure = matches!(kind, ErrorKind::ReplyTooLarge);
        let error = Error::from(kind);
        assert!(!error.is_invalid_request());
        assert_eq!(error.is_reply_too_large(), size_failure);
    }
    let invalid = Error::from(ErrorKind::Body);
    assert!(invalid.is_invalid_request());
    assert!(!invalid.is_reply_too_large());
}

#[test]
fn a_bound_rig_carried_is_still_read_as_the_bound() {
    let failure = Error::provider(through_rig(Error::from(ErrorKind::ReplyTooLarge)));

    assert!(failure.is_reply_too_large());
    assert!(!failure.is_refused());
    assert_eq!(failure.status(), None);
    assert_eq!(failure.to_string(), "the model provider failed the turn");
}

#[test]
fn a_destination_the_guard_refused_is_read_as_refused() {
    let refusal = SendError::Refused(Box::new(std::io::Error::other("blocked")));
    let failure = Error::provider(through_rig(refusal));

    assert!(failure.is_refused());
    assert!(!failure.is_reply_too_large());
    assert_eq!(failure.failure(), Some(Failure::Lost));
    assert!(
        failure
            .into_cause()
            .is_ok_and(|cause| matches!(cause.downcast_ref(), Some(ProviderError::Http(_))))
    );
}

#[test]
fn a_refusal_names_its_status_and_nothing_the_provider_wrote() {
    let failure = Error::provider(ProviderError::from_http_response(
        http::StatusCode::TOO_MANY_REQUESTS,
        r#"{"error":{"message":"your prompt said sk-live-secret"}}"#,
    ));

    assert_eq!(failure.status(), Some(429));
    assert_eq!(
        failure.to_string(),
        "the model provider refused the turn with status 429"
    );
    assert!(!format!("{failure}").contains("sk-live-secret"));
    assert!(
        !format!("{failure:?}").contains("sk-live-secret"),
        "Debug formatting must never echo provider response bodies"
    );
}

#[test]
fn a_failure_that_is_not_the_providers_is_handed_back_unchanged() {
    let failure = Error::unsendable("call-1");

    assert_eq!(failure.failure(), None);
    assert_eq!(failure.provider_code(), None);
    let back = failure.into_cause().err();

    assert!(back.as_ref().is_some_and(Error::is_unsendable));
    assert_eq!(back.as_ref().and_then(Error::status), None);
}

#[test]
fn a_provider_failure_is_named_by_what_failed_and_the_providers_code() {
    let answered = Error::provider(ProviderError::from_http_response(
        http::StatusCode::BAD_REQUEST,
        r#"{"error":{"code":"context_length_exceeded"}}"#,
    ));
    let ended = Error::provider(ProviderError::from_provider_body(
        r#"{"error":{"type":"overloaded_error"}}"#,
    ));

    assert_eq!(answered.failure(), Some(Failure::Refused { status: 400 }));
    assert_eq!(
        answered.provider_code().as_deref(),
        Some("context_length_exceeded")
    );
    assert_eq!(ended.failure(), Some(Failure::Ended));
    assert_eq!(ended.provider_code().as_deref(), Some("overloaded_error"));
    for (failure, kind) in [
        (ProviderError::Truncated, Failure::Lost),
        (
            ProviderError::Stalled(std::time::Duration::from_secs(5)),
            Failure::Lost,
        ),
        (ProviderError::Provider("diagnostic".into()), Failure::Ended),
        (
            ProviderError::Response("no choices".into()),
            Failure::Unread,
        ),
    ] {
        let failure = Error::provider(failure);
        assert_eq!(failure.failure(), Some(kind));
        assert_eq!(failure.provider_code(), None);
    }
    assert_eq!(
        Error::from(ErrorKind::StreamDeadline).failure(),
        Some(Failure::Lost)
    );
}

// Value: protects=a conversation the estimate counted short is shortened and
// sent again; fails_when=a refusal for length reads as any other, or one a
// shorter request would not change reads as one for length.
#[test]
fn only_a_refusal_for_length_says_the_context_is_full() {
    let refused = |status, body: &str| {
        Error::provider(ProviderError::from_http_response(status, body)).is_context_full()
    };
    let bad = http::StatusCode::BAD_REQUEST;
    for body in [
        r#"{"error":{"code":"context_length_exceeded"}}"#,
        r#"{"error":{"message":"This model's maximum context length is 128000 tokens."}}"#,
        r#"{"error":{"message":"prompt is too long: 213000 tokens > 200000 maximum"}}"#,
        r#"{"error":{"message":"The input token count (1200000) exceeds the maximum number"}}"#,
    ] {
        assert!(refused(bad, body), "{body}");
        let ended = Error::provider(ProviderError::from_provider_body(body));
        assert!(ended.is_context_full(), "after the reply began: {body}");
    }
    let busy = r#"{"error":{"message":"rate limit; maximum context length is 1"}}"#;
    assert!(!refused(http::StatusCode::TOO_MANY_REQUESTS, busy));
    assert!(!refused(bad, r#"{"error":{"message":"bad tool"}}"#));
    assert!(!refused(bad, ""));
    assert!(!Error::provider(ProviderError::Truncated).is_context_full());
    assert!(!Error::unsendable("call-1").is_context_full());
}

#[test]
fn a_silent_model_is_named_by_whether_its_limit_cut_it_short() {
    assert_eq!(
        Error::silent(false).to_string(),
        "the model answered nothing"
    );
    assert_eq!(
        Error::silent(true).to_string(),
        "the model reached its output limit before it answered"
    );
    assert_eq!(Error::silent(true).failure(), None, "no provider failed");
}

#[test]
fn the_kind_is_the_text_and_its_source_the_cause() {
    let source = serde_json::from_str::<serde_json::Value>("{").err();
    let failure = source.map(Error::unreadable);

    assert!(failure.as_ref().is_some_and(Error::is_unsendable));
    assert!(
        failure
            .as_ref()
            .and_then(|failure| failure.source())
            .is_some_and(<dyn std::error::Error>::is::<serde_json::Error>)
    );
    assert!(failure.is_some_and(|failure| format!("{failure:?}").contains("Unreadable")));
}

/// Whether `error` reads as `text`, is the caller's request error, and keeps
/// a cause of type `T`.
fn lifted_as<T: std::error::Error + 'static>(error: &Error, text: &str) -> bool {
    error.to_string() == text
        && error.is_invalid_request()
        && error.failure().is_none()
        && error.source().is_some_and(<dyn std::error::Error>::is::<T>)
}

#[test]
fn a_document_that_will_not_decode_is_the_callers_request_error() {
    let error = serde_json::from_str::<serde_json::Value>("{").map_err(Error::from);

    assert!(error.is_err_and(|error| lifted_as::<serde_json::Error>(
        &error,
        "the provider document cannot be decoded"
    )));
}

#[test]
fn a_request_rig_cannot_encode_or_prepare_is_the_callers_request_error() {
    let encode = Error::from(rig_core::error::EncodeError::request("no such option"));
    let prepare = Error::from(ProviderError::request("no such option"));

    assert!(lifted_as::<rig_core::error::EncodeError>(
        &encode,
        "inference request cannot be encoded"
    ));
    assert!(lifted_as::<ProviderError>(
        &prepare,
        "inference request is unsupported"
    ));
}

#[test]
fn an_endpoint_that_is_not_a_url_is_the_callers_request_error() {
    let error = url::Url::parse("not a url").map_err(Error::from);

    assert!(error.is_err_and(|error| {
        lifted_as::<url::ParseError>(&error, "inference endpoint is not a valid URL")
            && !error.is_refused()
            && !error.is_reply_too_large()
    }));
}

#[test]
fn debug_formatting_covers_every_variant_without_echoing_secrets() {
    let json_err = || {
        serde_json::from_str::<serde_json::Value>("{")
            .err()
            .unwrap_or_else(|| unreachable!())
    };
    let kinds = wire_kinds(json_err);
    #[cfg(feature = "reqwest")]
    let kinds = with_reqwest_kinds(kinds, json_err);
    for kind in kinds {
        let kind_dbg = format!("{kind:?}");
        assert_ne!(kind_dbg, "");
        let err = Error::from(kind);
        let err_dbg = format!("{err:?}");
        assert!(err_dbg.contains(&kind_dbg));
    }
}

/// One failure of every kind the wires alone raise.
fn wire_kinds(json_err: fn() -> serde_json::Error) -> Vec<ErrorKind> {
    let url_err = url::Url::parse("not a url")
        .err()
        .unwrap_or_else(|| unreachable!());
    let empty_tool = rig_core::message::ToolName::new(String::new())
        .err()
        .unwrap_or_else(|| unreachable!());
    vec![
        ErrorKind::Document { source: json_err() },
        ErrorKind::Encode {
            source: rig_core::error::EncodeError::request("x"),
        },
        ErrorKind::Request {
            source: ProviderError::request("x"),
        },
        ErrorKind::Url { source: url_err },
        ErrorKind::Endpoint,
        ErrorKind::Dialect,
        ErrorKind::Body,
        ErrorKind::OutputLimit,
        ErrorKind::ReplyTooLarge,
        ErrorKind::Silent { cut: false },
        ErrorKind::StreamDeadline,
        ErrorKind::Multipart,
        ErrorKind::ContextLimit,
        ErrorKind::Provider {
            source: ProviderError::from_http_response(
                http::StatusCode::BAD_REQUEST,
                r#"{"error":{"code":"context_length_exceeded"}}"#,
            ),
        },
        ErrorKind::Unsendable {
            call_id: "c1".into(),
        },
        ErrorKind::Unnamed {
            call_id: "c2".into(),
            source: empty_tool,
        },
        ErrorKind::Unreadable { source: json_err() },
    ]
}

/// `kinds`, and after them the kinds only a build with the default transport
/// has.
#[cfg(feature = "reqwest")]
fn with_reqwest_kinds(
    mut kinds: Vec<ErrorKind>,
    json_err: fn() -> serde_json::Error,
) -> Vec<ErrorKind> {
    #[expect(
        clippy::disallowed_methods,
        reason = "unit test forces a reqwest client builder error without network IO"
    )]
    let client_err = reqwest::Client::builder()
        .user_agent("\n")
        .build()
        .err()
        .unwrap_or_else(|| unreachable!());
    kinds.extend([
        ErrorKind::Unregistered {
            provider: "p".into(),
        },
        ErrorKind::UnknownModel {
            provider: "p".into(),
            model: "m".into(),
        },
        ErrorKind::MissingKey {
            variable: "KEY".into(),
        },
        ErrorKind::Catalog {
            provider: "p".into(),
            source: std::sync::Arc::new(json_err()),
        },
        ErrorKind::Client { source: client_err },
    ]);
    kinds
}
