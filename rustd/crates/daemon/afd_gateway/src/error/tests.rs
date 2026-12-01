//! Each failure keeps the code, retry answer and metric reason the runner and dashboards read.

use super::{Error, ErrorKind};
use crate::Operation;
use af_core::error_code::{self, ErrorCode};
use af_wire::protocol::StreamKind;

type Proof = Result<(), Box<dyn std::error::Error + Send + Sync>>;

#[track_caller]
fn assert_class(error: &Error, code: ErrorCode, detail: &str, retryable: bool, reason: &str) {
    assert_eq!(error.code(), code, "{error}");
    assert_eq!(error.detail(), detail, "{error}");
    assert_eq!(error.retryable(), retryable, "{error}");
    assert_eq!(error.reason(), reason, "{error}");
}

#[test]
fn refused_bindings_and_malformed_messages_never_ask_for_a_retry() -> Proof {
    let identifier = af_core::id::Uuid7::parse("not-an-identifier").map(drop);
    let json = serde_json::from_str::<u8>("not json").map(drop);
    let cases = [
        (
            Error::from(ErrorKind::Binding),
            error_code::AUTH_FORBIDDEN,
            "Attach this kind to the physical connection that authenticated its connection.",
            "binding",
        ),
        (
            Error::from(ErrorKind::DuplicateStream {
                kind: StreamKind::Work,
            }),
            error_code::INVALID_REQUEST,
            "The work kind is already attached. Open each kind once.",
            "binding",
        ),
        (
            Error::from(identifier.err().ok_or("a malformed identifier parsed")?),
            error_code::UUIDV7_INVALID_ID_SHAPE,
            "The message contains an invalid UUIDv7 identifier.",
            "protocol",
        ),
        (
            Error::from(json.err().ok_or("malformed JSON parsed")?),
            error_code::INVALID_REQUEST,
            "The message is not valid JSON for this runner protocol.",
            "protocol",
        ),
        (
            Error::from(ErrorKind::MissingHeader {
                header: af_wire::protocol::CONNECTION_HEADER,
            }),
            error_code::INVALID_REQUEST,
            "Required runner stream header 'agentsfleet-runner-connection' is missing.",
            "metadata",
        ),
    ];
    for (error, code, detail, reason) in cases {
        assert_class(&error, code, detail, false, reason);
    }
    Ok(())
}

#[tokio::test]
async fn transient_failures_keep_the_run_deadline_and_ask_for_a_retry() -> Proof {
    let elapsed = tokio::time::timeout(std::time::Duration::ZERO, std::future::pending::<()>())
        .await
        .err()
        .ok_or("a zero deadline did not elapse")?;
    let timeout = Error::from(ErrorKind::Timeout {
        operation: Operation::Renewal,
        source: elapsed,
    });
    assert_class(
        &timeout,
        error_code::INTERNAL_OPERATION_FAILED,
        "The stream timed out while renewing work. Retain the last confirmed run deadline.",
        true,
        "timeout",
    );
    let closed = Error::from(ErrorKind::Closed);
    assert_class(
        &closed,
        error_code::INTERNAL_OPERATION_FAILED,
        "The connection ended. Reconnect before the last confirmed run deadline.",
        true,
        "closed",
    );
    let query = Error::from(sqlx::Error::PoolTimedOut);
    assert_class(
        &query,
        error_code::INTERNAL_DB_QUERY,
        "The database did not confirm the operation. Retain the last confirmed run deadline.",
        true,
        "database",
    );
    let connection_worker = tokio::spawn(std::future::pending::<()>());
    connection_worker.abort();
    let worker = Error::from(
        connection_worker
            .await
            .err()
            .ok_or("the aborted connection worker joined")?,
    );
    assert_class(
        &worker,
        error_code::INTERNAL_OPERATION_FAILED,
        "A connection worker stopped. Reconnect before the last confirmed run deadline.",
        true,
        "worker",
    );
    let http = Error::from(
        http::Response::builder()
            .status(1_000_u16)
            .body(())
            .err()
            .ok_or("an out-of-range status built a response")?,
    );
    assert_class(
        &http,
        error_code::INTERNAL_OPERATION_FAILED,
        "The server could not construct its response. Retry with backoff.",
        true,
        "internal",
    );
    Ok(())
}

/// A pool on a Postgres nobody answers on refuses the way a lost datastore does.
async fn unreachable() -> Result<afd_db::Error, &'static str> {
    afd_db::test_util::unreachable_db()
        .acquire()
        .await
        .err()
        .ok_or("the unreachable pool lent a connection")
}

#[tokio::test]
async fn a_lost_datastore_asks_for_a_retry() -> Proof {
    assert_class(
        &Error::from(unreachable().await?),
        error_code::INTERNAL_DB_UNAVAILABLE,
        "The database did not confirm the operation. Retain the last confirmed run deadline.",
        true,
        "database",
    );
    Ok(())
}

#[test]
fn every_operation_keeps_its_metric_label_and_sentence() {
    let table = [
        (
            Operation::Opening,
            "opening",
            "confirming the runner connection",
        ),
        (Operation::Assign, "assign", "assigning work"),
        (Operation::Heartbeat, "heartbeat", "recording a heartbeat"),
        (Operation::Recheck, "recheck", "checking the current owner"),
        (Operation::Renewal, "renewal", "renewing work"),
        (Operation::Progress, "progress", "publishing progress"),
        (Operation::Report, "report", "settling a report"),
        (Operation::Folds, "folds", "reading pending inputs"),
        (
            Operation::TurnCheckpoint,
            "turn_checkpoint",
            "saving or restoring a turn checkpoint",
        ),
        (
            Operation::Context,
            "context",
            "reading or saving a setup context",
        ),
        (Operation::Write, "write", "sending a response"),
        (Operation::Drain, "drain", "closing the runner connection"),
    ];
    for (operation, label, sentence) in table {
        assert_eq!(operation.as_str(), label);
        assert_eq!(operation.to_string(), sentence);
    }
}

#[test]
fn an_undelivered_frame_is_dropped_and_its_closed_channel_retries() -> Proof {
    let (sender, receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
    drop(receiver);
    let undelivered = sender
        .try_send(b"private frame bytes".to_vec())
        .err()
        .map(|refused| match refused {
            tokio::sync::mpsc::error::TrySendError::Closed(bytes)
            | tokio::sync::mpsc::error::TrySendError::Full(bytes) => {
                tokio::sync::mpsc::error::SendError(bytes)
            }
        });
    let closed = super::closed_send(undelivered.ok_or("the closed channel accepted the frame")?);
    assert!(matches!(closed.kind(), ErrorKind::ChannelSend { .. }));
    assert!(closed.retryable());
    assert_eq!(closed.reason(), "closed");
    assert!(!format!("{closed:?}").contains("private"));
    Ok(())
}

// Value: protects=missing checkpoint storage answers not retryable, naming
// the setting, while an outage still asks for a retry; fails_when=the
// unconfigured refusal maps to a 5xx problem and the runner retries a
// setting; why_new=no storage answered as the retryable outage code;
// seam=the gateway's classification of the fleet service's refusal.
#[test]
fn the_unconfigured_refusal_is_not_retryable_and_an_outage_is() {
    use afd_fleet::run::turn_checkpoint::TurnCheckpointRefusal;
    let unconfigured = Error::from(afd_fleet::Error::from(TurnCheckpointRefusal::Unconfigured));
    assert_eq!(unconfigured.code(), error_code::RUN_CHECKPOINT_UNCONFIGURED);
    assert!(!unconfigured.retryable(), "a setting is not retried");
    assert!(
        unconfigured.detail().contains("[checkpoint.storage]"),
        "{}",
        unconfigured.detail()
    );
    let outage = Error::from(afd_fleet::Error::from(TurnCheckpointRefusal::Unavailable));
    assert!(outage.retryable(), "an outage still is");
}

// Value: protects=a cordoned or drained runner is told to keep reconnecting
// while a revoked one is told to stop; fails_when=every authority refusal is
// terminal again; seam=the classification every stream answer and GoAway uses.
#[test]
fn a_paused_runner_retries_and_a_revoked_one_stops() {
    use afd_runner::capacity::authority::Refusal;
    let paused = Error::from(ErrorKind::Authority {
        refusal: Refusal::Paused,
    });
    assert_eq!(paused.code(), error_code::RUN_ADMIN_PAUSED);
    assert!(paused.retryable(), "a cordon is lifted by an operator");
    assert_eq!(paused.reason(), "paused");
    assert!(paused.detail().contains("cordoned or drained"));
    let revoked = Error::from(ErrorKind::Authority {
        refusal: Refusal::Revoked,
    });
    assert_eq!(revoked.code(), error_code::RUN_ADMIN_STATE_BLOCKED);
    assert!(!revoked.retryable(), "revocation is terminal");
}
