#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "plain clients only manufacture reqwest errors (a refused loopback connect, an unbuildable user agent) for the error mapping under test"
)]

use af_core::error_code;

use super::{Error, raise};
use crate::client::{Method, Verb};

#[test]
fn every_verb_logs_under_its_own_family() {
    for verb in [Verb::Load, Verb::Capture, Verb::Recall] {
        assert_eq!(verb.code(), error_code::MEM_UNAVAILABLE, "{verb:?}");
    }
    let internal = Verb::ALL
        .iter()
        .filter(|verb| verb.code() == error_code::INTERNAL_OPERATION_FAILED)
        .count();
    assert_eq!(
        internal,
        Verb::ALL.len() - 3,
        "every other verb is internal"
    );
    assert_eq!(Verb::Renew.to_string(), "renew");
    assert_eq!(Verb::ScheduleCreate.to_string(), "schedule_create");
    // Lower snake case, the shape every `event` name in the log already has.
    for verb in Verb::ALL {
        assert_eq!(verb.to_string(), verb.as_str());
        assert!(
            verb.as_str()
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
            "{verb:?} logs in lower snake case"
        );
    }
    assert!(Verb::Load.method() == Method::Get && Verb::Report.method() == Method::Post);
}

#[test]
fn a_refusal_carries_the_daemons_code_and_status_through() {
    let body = br#"{"error_code":"UZ-RUN-012","detail":"no credits"}"#;
    let refusal = raise::refused_with_body(Verb::Renew, 402, body);

    assert_eq!(
        refusal.refusal_code(),
        Some(error_code::RUN_RENEWAL_NO_CREDITS)
    );
    assert_eq!(refusal.refusal_status(), Some(402));
    assert_eq!(refusal.code(), error_code::RUN_RENEWAL_NO_CREDITS);
    assert!(!refusal.is_retryable());
    assert!(
        refusal.to_string().contains("refused the renew call (402)"),
        "{refusal}"
    );
}

#[test]
fn a_refusal_without_a_known_code_falls_back_by_status_then_verb() {
    let unknown = raise::refused_with_body(Verb::Renew, 409, br#"{"error_code":"UZ-NOPE-999"}"#);
    let unreadable = raise::refused_with_body(Verb::Report, 400, b"<html>");
    let unauthorized = raise::refused(Verb::Heartbeat, 401, None);
    let absent = raise::refused(Verb::Load, 404, None);

    assert_eq!(unknown.code(), error_code::RUN_LOST);
    assert_eq!(unreadable.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(unreadable.refusal_code(), None);
    assert!(unauthorized.is_unauthorized());
    assert_eq!(unauthorized.code(), error_code::RUN_INVALID_RUNNER_TOKEN);
    assert!(absent.refusal_status() == Some(404) && !absent.is_unauthorized());
}

#[test]
fn a_stopped_runner_names_its_refused_token() {
    let stopped = raise::token_refused();

    assert!(stopped.is_unauthorized());
    assert_eq!(stopped.code(), error_code::RUN_INVALID_RUNNER_TOKEN);
    assert_eq!(stopped.refusal_status(), None);
}

#[test]
fn a_blip_is_retryable_and_names_its_verb_family() {
    let busy = raise::unavailable(Verb::Load, 503);

    assert!(busy.is_retryable());
    assert!(!busy.is_unauthorized());
    assert_eq!((busy.refusal_code(), busy.refusal_status()), (None, None));
    assert_eq!(busy.code(), error_code::MEM_UNAVAILABLE);
}

#[test]
fn an_outage_carries_the_daemons_code_and_stays_retryable() {
    let storage = raise::unavailable_with_body(
        Verb::DurableTaskCheckpointPlan,
        503,
        br#"{"error_code":"UZ-DT-009","detail":"checkpoint storage is unavailable"}"#,
    );
    let unreadable = raise::unavailable_with_body(Verb::Load, 502, b"<html>");
    let unnamed = raise::unavailable_with_body(Verb::Load, 503, br#"{"detail":"busy"}"#);

    assert!(storage.is_retryable() && unreadable.is_retryable());
    assert_eq!(unnamed.code(), error_code::MEM_UNAVAILABLE);
    assert_eq!(storage.code(), error_code::DURABLE_TASK_STORAGE_UNAVAILABLE);
    assert_eq!(
        (storage.refusal_code(), storage.refusal_status()),
        (None, None)
    );
    assert_eq!(unreadable.code(), error_code::MEM_UNAVAILABLE);
}

#[tokio::test]
async fn a_transport_failure_is_retryable() {
    let unreachable = reqwest::Client::new()
        .get("http://127.0.0.1:1/")
        .send()
        .await
        .unwrap_err();
    let failure = raise::transport(Verb::Load)(unreachable);

    assert!(failure.is_retryable());
    assert_eq!(failure.code(), error_code::MEM_UNAVAILABLE);
    assert!(std::error::Error::source(&failure).is_some());
}

#[test]
fn local_failures_log_as_internal() {
    let decode = serde_json::from_str::<u8>("x").unwrap_err();
    let encode = serde_json::from_str::<u8>("y").unwrap_err();
    let unbuildable = reqwest::Client::builder()
        .user_agent("\n")
        .build()
        .unwrap_err();
    let failures: Vec<Error> = vec![
        raise::malformed(Verb::Heartbeat)(decode),
        raise::encode(encode),
        raise::config("unset"),
        url::Url::parse("no scheme").unwrap_err().into(),
        raise::client(unbuildable),
        std::io::Error::other("disk").into(),
        af_core::id::Uuid7::parse("nope").unwrap_err().into(),
        raise::git("acme/widget", "fetched")(Box::new(std::io::Error::other("refused"))),
    ];

    for failure in &failures {
        assert_eq!(
            failure.code(),
            error_code::INTERNAL_OPERATION_FAILED,
            "{failure}"
        );
        assert!(!failure.is_retryable());
    }
}

#[test]
fn a_git_failure_names_the_repository_and_keeps_the_librarys_reason() {
    let failure =
        raise::git("acme/widget", "checked out")(Box::new(std::io::Error::other("no branch")));

    assert!(
        failure
            .to_string()
            .ends_with("repository acme/widget could not be checked out"),
        "{failure}"
    );
    let cause = std::error::Error::source(&failure).unwrap();
    assert_eq!(cause.to_string(), "no branch");
}

#[test]
fn transport_loss_and_protocol_breaks_log_different_codes_and_retry_differently() {
    let lost = raise::stream_disconnected(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
    assert_eq!(lost.code(), error_code::RUN_STREAM_DISCONNECTED);
    assert!(lost.is_retryable(), "a lost stream reconnects");
    assert_eq!(lost.refusal_code(), None);
    let broken = raise::stream_protocol(std::io::Error::other("fixture frame"));
    assert_eq!(broken.code(), error_code::RUN_PROTOCOL_UNSUPPORTED);
    assert!(!broken.is_retryable(), "a protocol break never retries");
    let busy = raise::unavailable(Verb::Open, 503);
    assert!(busy.is_retryable(), "an overloaded opening retries");
    assert_eq!(busy.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(busy.refusal_status(), None);
    assert_eq!(Verb::Open.to_string(), "stream_open");
}

#[test]
fn a_checkpoint_transfer_failure_names_its_operation_and_logs_as_internal() {
    let unbuildable = reqwest::Client::builder()
        .user_agent("\n")
        .build()
        .unwrap_err();
    let failure = raise::checkpoint_transfer("upload")(unbuildable);
    assert!(matches!(
        failure.kind(),
        super::ErrorKind::CheckpointTransfer { operation, .. } if *operation == "upload"
    ));
    assert_eq!(failure.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert!(!failure.is_retryable());
    assert!(
        failure
            .to_string()
            .contains("checkpoint upload did not complete"),
        "{failure}"
    );
}

/// A refusal of the egress allowlist by the engine keeps the engine's code,
/// and crosses the engine seam as that refusal; a failure that is no such
/// refusal crosses with none.
#[test]
fn an_egress_failure_crosses_the_engine_seam_as_the_refusal_it_carries() {
    let refusal = afr_engine::Error::from(std::io::Error::other("the list would not take"));
    let (code, detail) = (refusal.code(), refusal.detail());

    let failure = raise::egress(refusal);

    assert_eq!(failure.code(), code);
    let crossed = afr_engine::EngineFailure::seam(&failure).unwrap();
    assert_eq!((crossed.code(), crossed.detail()), (code, detail));
    assert!(afr_engine::EngineFailure::seam(&raise::config("a setting")).is_none());
}
