//! When a goal check is sent again: on transient transport errors, 408, 429,
//! or 5xx provider responses, and at most [`DECISION_SENDS`] times in all.

use std::time::Duration;

use af_wire::durable_task::{
    DECISION_SENDS, DecisionReceipt, DecisionRetryDelay, DecisionUnavailableCause,
};
use backon::{BackoffBuilder as _, ExponentialBuilder};

/// Why a call that left without an answer has none, as its receipt says it.
pub(super) fn unavailable(failure: &af_providers::Error) -> DecisionUnavailableCause {
    if failure.decision_timed_out() {
        return DecisionUnavailableCause::Timeout;
    }
    if failure.decision_response_invalid() {
        return DecisionUnavailableCause::Response;
    }
    failure
        .decision_status()
        .map_or(DecisionUnavailableCause::Transport, |status| {
            let retry_delay =
                failure
                    .decision_retry_after()
                    .map_or(DecisionRetryDelay::Unspecified, |delay| {
                        u32::try_from(delay.as_millis())
                            .map_or(DecisionRetryDelay::TooLong, |milliseconds| {
                                DecisionRetryDelay::WithinBudget { milliseconds }
                            })
                    });
            DecisionUnavailableCause::ProviderStatus {
                status,
                retry_delay,
            }
        })
}

/// The waits between one goal check's sends, one fewer than its sends: what a
/// provider that names no wait of its own is given.
pub(super) fn waits() -> backon::ExponentialBackoff {
    ExponentialBuilder::default()
        .with_min_delay(Duration::from_secs(1))
        .with_max_times(usize::from(DECISION_SENDS - 1))
        .with_jitter()
        .build()
}

/// How long until `receipt`'s call is sent again: what its provider asked, or
/// `wait` when it named nothing. `None` when another send would not help.
pub(super) fn retry_delay(receipt: &DecisionReceipt, wait: Duration) -> Option<Duration> {
    match receipt {
        DecisionReceipt::Unknown {
            cause:
                DecisionUnavailableCause::ProviderStatus {
                    status: 408 | 429 | 500..=599,
                    retry_delay,
                },
        } => match retry_delay {
            DecisionRetryDelay::Unspecified => Some(wait),
            DecisionRetryDelay::WithinBudget { milliseconds } => {
                Some(Duration::from_millis(u64::from(*milliseconds)))
            }
            DecisionRetryDelay::TooLong => None,
        },
        DecisionReceipt::Unknown {
            cause: DecisionUnavailableCause::Transport,
        } => Some(wait),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{DecisionUnavailableCause, Duration, unavailable};
    use crate::recovery::TestHttpsServer;
    use axum::http::{HeaderMap, StatusCode};

    // Value: protects=a check whose provider stayed silent says it was not
    // answered in time; fails_when=the request's own deadline reads as a lost
    // connection; seam=one real request to a listener that never answers.
    #[tokio::test]
    async fn a_request_that_ran_out_of_time_is_a_timeout()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let (status, headers) = (StatusCode::OK, HeaderMap::new());
        let server = TestHttpsServer::with_headers(status, Vec::new(), false, headers).await?;
        let request = server
            .client()
            .get(format!("https://{}", silent.local_addr()?))
            .timeout(Duration::from_millis(20));
        let Err(late) = request.send().await else {
            return Err("a silent provider answered".into());
        };
        let failure = af_providers::Error::lost(late);
        assert_eq!(unavailable(&failure), DecisionUnavailableCause::Timeout);
        Ok(())
    }
}
