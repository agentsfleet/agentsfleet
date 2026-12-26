//! The one record and count of a memory backend that did not do its work.

use af_core::error_code::{Coded as _, Logged};
use af_observability::metrics::label::memory::{
    HttpStatusClass, MemoryOperation, MemoryProviderCode,
};
use af_observability::producers::memory as memory_metrics;

use super::failure::{BackendError, Held};

/// Event logged whenever an external memory backend times out or degrades.
pub const EVENT_BACKEND_DEGRADED: &str = "memory_backend_degraded";

/// Logs and counts a degraded backend operation, without credentials or payloads.
pub fn log_degraded(operation: MemoryOperation, error: &BackendError) {
    memory_metrics::degraded(
        operation,
        HttpStatusClass::of(error.http_status()),
        metric_code(error),
    );
    let (vector_length, vector_needed) = match error {
        BackendError::UnusableVector { length, needed } => (Some(*length), Some(*needed)),
        _ => (None, None),
    };
    let (cause_error_code, reason) = match error {
        BackendError::Datastore { cause, refused } => {
            let Logged { error_code, reason } = cause.logged();
            // Postgres quotes the data it refuses, which is the turn's own.
            (Some(error_code), (!refused).then_some(reason))
        }
        _ => (None, None),
    };
    let (operation, error_code, http_status, provider_code, event) = (
        operation.as_str(),
        error.code(),
        error.http_status(),
        error.provider_code(),
        EVENT_BACKEND_DEGRADED,
    );
    tracing::warn!(
        operation,
        error_code,
        http_status,
        provider_code,
        vector_length,
        vector_needed,
        cause_error_code,
        reason,
        event
    );
}

/// The closed reason an operator acts on, for the degraded counter.
fn metric_code(error: &BackendError) -> MemoryProviderCode {
    match (error.held(), error) {
        (Some(Held::OutOfQuota), _) => MemoryProviderCode::InsufficientQuota,
        (Some(Held::KeyRefused), _) | (None, BackendError::Http { status: 403, .. }) => {
            MemoryProviderCode::Auth
        }
        (None, BackendError::Timeout) => MemoryProviderCode::Timeout,
        (None, BackendError::Http { status: 429, .. }) => MemoryProviderCode::RateLimited,
        (None, _) => MemoryProviderCode::Other,
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::sync::Arc;

    use af_core::test_util::trace::Capture;
    use af_observability::metrics::label::memory::MemoryOpOutcome;

    use super::*;

    /// What Postgres said, quoting the row it was given.
    const SAID: &str = "invalid input for the staging region";

    fn datastore(refused: bool) -> BackendError {
        let said = sqlx::Error::Protocol(SAID.to_owned());
        BackendError::Datastore {
            cause: Arc::new(crate::error::query("write a fact")(said)),
            refused,
        }
    }

    // Value: protects=an operator reads why Postgres did not answer, and a
    // turn's own words never reach the log; fails_when=the cause is reduced to
    // its class, or a refusal's text, which quotes the data, is written out;
    // seam=the degraded record of both classes.
    #[test]
    fn a_datastore_failure_is_logged_with_its_cause_unless_it_quotes_the_turn() {
        for (refused, code, outcome) in [
            (false, "unavailable", MemoryOpOutcome::Unavailable),
            (true, "bad_response", MemoryOpOutcome::BadResponse),
        ] {
            let failure = datastore(refused);
            assert_eq!(failure.is_retryable(), !refused);
            assert_eq!(failure.is_final(), refused);
            assert_eq!(failure.metric_outcome(), outcome);
            assert_eq!(failure.held(), None);
            assert_eq!(
                failure.to_string(),
                "memory datastore failed: statement failed during write a fact"
            );
            assert!(
                failure
                    .source()
                    .is_some_and(<dyn std::error::Error>::is::<crate::Error>)
            );

            let records = Capture::install();
            log_degraded(MemoryOperation::Ingest, &failure);
            let record = records.only(EVENT_BACKEND_DEGRADED);

            assert_eq!(record.field("error_code"), Some(code));
            assert_eq!(record.field("cause_error_code"), Some("UZ-INTERNAL-002"));
            let told = record.field("reason");
            assert_eq!(told.is_some_and(|told| told.contains(SAID)), !refused);
            assert_eq!(told.is_none(), refused, "{told:?}");
        }
    }

    #[test]
    fn each_refusal_of_a_key_has_its_own_reason() {
        let reasons = [Held::OutOfQuota, Held::KeyRefused].map(Held::as_str);
        assert_eq!(reasons, ["out_of_quota", "key_refused"]);
    }
}
