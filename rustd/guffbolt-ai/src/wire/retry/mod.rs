//! Bounded retry of one turn's request, before any of its stream is read.
//!
//! `backon` runs the loop; what is decided here is which answers are worth
//! another send and how long to wait. rig reads both from the refusal: a rate
//! limit or a server fault is retried, a spent quota and any other refusal is
//! not, and the wait is the one its headers or its body names. A send that was
//! not answered is retried too, unless the embedder's guard refused its
//! destination: that is refused the same way every time.
//! Nothing is retried once a stream has started, since its chunks have
//! already gone out live. A wait the provider asks for past the wait ceiling
//! is not waited: the run would spend its time asleep, so the turn ends with
//! the status instead. No backoff between sends is waited past that ceiling
//! either, its jitter included.
//!
//! The last answer, a refusal included, is handed back as it arrived, so the
//! wire library reading it keeps its status, its headers and the provider's
//! own error code.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use backon::{BackoffBuilder as _, ExponentialBuilder, Retryable as _};
use bytes::{Bytes, BytesMut};
use futures_util::{StreamExt as _, stream};
use http::header::HeaderMap;
use http::{Response, StatusCode};
use rig_core::error::{ErrorReport, ProviderError};

use super::observe::Observer;
use super::stream::READ_TIMEOUT;
use super::transport::{Body, SendError, Sender, Sent, within};

/// Five sends of one request: a provider's error is often gone within the half
/// minute their waits add up to. A default, as each number here is: [`Retry`]
/// sets another.
// limit: CH02
const ATTEMPTS: usize = 5;
/// Six openings of one turn, one more than its sends: a turn is opened again
/// only while its reply has shown nothing and cost nothing.
// limit: CH03
const OPENINGS: usize = 6;
/// The first backoff, before jitter.
const BACKOFF: Duration = Duration::from_secs(1);
/// The longest `Retry-After` waited: 60 s, the window a per-minute rate
/// limit resets in. A provider that asks for longer is out of quota, not busy.
// limit: CH05
const WAIT_CEILING: Duration = Duration::from_secs(60);
/// The most of a refusal's body rig reads, so no more is read here.
// limit: CH08
const REFUSAL_MAX_BYTES: usize = 1 << 20;

/// How often a turn's request is sent and its stream opened. Totals include
/// the first send or opening.
///
/// A request that must not be repeated
/// ([`Request::single_attempt`](crate::Request::single_attempt)) is sent and
/// opened once, whatever these say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retry {
    pub(crate) attempts: usize,
    pub(crate) openings: usize,
    pub(crate) backoff: Duration,
    pub(crate) wait_ceiling: Duration,
}

impl Default for Retry {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Retry {
    /// Five sends and six openings, a 1 s first backoff, and no wait past
    /// 60 s.
    pub const DEFAULT: Self = Self {
        attempts: ATTEMPTS,
        openings: OPENINGS,
        backoff: BACKOFF,
        wait_ceiling: WAIT_CEILING,
    };

    /// The same retry, sending one request at most `attempts` times before
    /// any of its body is read.
    #[must_use]
    pub const fn with_attempts(mut self, attempts: usize) -> Self {
        self.attempts = attempts;
        self
    }

    /// The same retry, opening a turn at most `openings` times; only before
    /// visible output or known spend.
    #[must_use]
    pub const fn with_openings(mut self, openings: usize) -> Self {
        self.openings = openings;
        self
    }

    /// The same retry, its exponential backoff starting at `backoff`.
    #[must_use]
    pub const fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// The same retry, a provider asking for a longer wait than
    /// `wait_ceiling` ending the attempt instead. The backoff grows to
    /// `wait_ceiling` and no further; a first backoff set longer than it is
    /// never waited, so that retry sends again only when the provider asks
    /// for a wait within it.
    #[must_use]
    pub const fn with_wait_ceiling(mut self, wait_ceiling: Duration) -> Self {
        self.wait_ceiling = wait_ceiling;
        self
    }

    /// The wait before a turn whose opening `attempt`, from 1, ended in
    /// `failure` is opened again: what the provider asks, or else what a send
    /// that failed as often would wait. `None` when the openings are spent or
    /// the wait is past the ceiling.
    pub(crate) fn before_reopening(
        self,
        failure: &ProviderError,
        attempt: usize,
    ) -> Option<Duration> {
        let mut backoffs = self.backoffs(self.openings).build();
        let backoff = backoffs.nth(attempt.saturating_sub(1))?;
        let backoff = backoff.min(self.longest_backoff());
        let wait = asked(&failure.report()).unwrap_or(backoff);
        (wait <= self.wait_ceiling).then_some(wait)
    }

    /// The waits between `tries` tries, each about twice the last.
    fn backoffs(self, tries: usize) -> ExponentialBuilder {
        ExponentialBuilder::default()
            .with_min_delay(self.backoff)
            .with_max_delay(self.longest_backoff())
            .with_max_times(tries.saturating_sub(1))
            .with_jitter()
    }

    /// The longest the backoff grows: the wait ceiling, or the first backoff
    /// when that was set longer.
    fn longest_backoff(self) -> Duration {
        self.wait_ceiling.max(self.backoff)
    }

    /// The wait before the next send after `unanswered`, of the `backoff`
    /// the policy offers; `None` stops.
    ///
    /// The policy caps a backoff and then adds its jitter, up to as much
    /// again, so what it offers may pass its cap. Cut back to the cap, the
    /// jitter alone never takes a wait past the ceiling and ends the retries.
    fn wait(self, unanswered: &Unanswered, backoff: Option<Duration>) -> Option<Duration> {
        let backoff = backoff.map(|backoff| backoff.min(self.longest_backoff()));
        unanswered.wait(backoff, self.wait_ceiling)
    }
}

/// One retry about to happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retrying {
    /// The send that failed, from 1.
    pub attempt: u32,
    /// The status it failed with; none for a send that never got one.
    pub status: Option<u16>,
    /// How long until the next send.
    pub wait: Duration,
}

/// A [`Sender`] that sends again under a [`Retry`].
pub(crate) struct Retried {
    inner: Arc<dyn Sender>,
    retry: Retry,
    observer: Option<Arc<dyn Observer>>,
    idle: Duration,
    bound: Option<usize>,
}

impl Retried {
    pub(crate) fn new(
        inner: Arc<dyn Sender>,
        retry: Retry,
        observer: Option<Arc<dyn Observer>>,
    ) -> Self {
        Self {
            inner,
            retry,
            observer,
            idle: READ_TIMEOUT,
            bound: None,
        }
    }

    /// The same sender, failing a send the provider leaves in silence for
    /// `idle`, and reading no more than about `bound` bytes of a refusal to
    /// decide on another send. That reading takes no longer than the first
    /// backoff, or a second when that is longer: a slower refusal costs more
    /// than it tells.
    #[must_use]
    pub(crate) const fn within(mut self, idle: Duration, bound: Option<usize>) -> Self {
        self.idle = idle;
        self.bound = bound;
        self
    }
}

impl Sender for Retried {
    fn send(&self, request: http::Request<Bytes>) -> Sent {
        let inner = Arc::clone(&self.inner);
        let observer = self.observer.clone();
        let (retry, idle, bound) = (self.retry, self.idle, self.bound);
        let grace = retry.backoff.max(BACKOFF);
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let mut attempt = 0;
            let sent = (async || {
                let request = http::Request::from_parts(parts.clone(), body.clone());
                match within(idle, inner.send(request)).await {
                    Ok(response) if response.status().is_success() => Ok(response),
                    Ok(refusal) => Err(Unanswered::refused(refusal, grace, bound).await),
                    Err(failure) => Err(Unanswered::Transport(failure)),
                }
            })
            .retry(retry.backoffs(retry.attempts))
            .when(Unanswered::retryable)
            .adjust(|failure, delay| retry.wait(failure, delay))
            .notify(|unanswered, wait| {
                attempt += 1;
                let status = unanswered.status();
                if let Some(observer) = &observer {
                    observer.retrying(Retrying {
                        attempt,
                        status,
                        wait,
                    });
                }
            })
            .await;
            sent.or_else(Unanswered::into_answer)
        })
    }
}

/// Why one send did not answer.
enum Unanswered {
    /// The provider answered with a status other than success.
    Status {
        /// Boxed: a refusal is the rare arm, and the retry loop moves this
        /// value on every attempt.
        response: Box<Response<Body>>,
        /// Whether the refusal reads as one another send may pass.
        retryable: bool,
        retry_after: Option<Duration>,
    },
    /// The send never got a status.
    Transport(SendError),
}

impl Unanswered {
    /// `response`, a refusal, read for what it says of sending again: no more
    /// than rig reads of one, or `bound` when that is less, and for no longer
    /// than `grace`. It is handed on with whatever was left unread.
    async fn refused(response: Response<Body>, grace: Duration, bound: Option<usize>) -> Self {
        let (parts, mut body) = response.into_parts();
        let most = bound.map_or(REFUSAL_MAX_BYTES, |bound| bound.min(REFUSAL_MAX_BYTES));
        let mut read = BytesMut::new();
        let reading = async {
            while read.len() < most {
                let Some(Ok(chunk)) = body.next().await else {
                    return true;
                };
                read.extend_from_slice(&chunk);
            }
            false
        };
        let ended = tokio::time::timeout(grace, reading).await.unwrap_or(false);
        let report = report(parts.status, &parts.headers, &read);
        let head = stream::once(std::future::ready(Ok(read.freeze())));
        let body = if ended {
            head.boxed()
        } else {
            head.chain(body).boxed()
        };
        Self::Status {
            retryable: report.is_retryable(),
            retry_after: asked(&report),
            response: Box::new(Response::from_parts(parts, body)),
        }
    }

    /// Whether another send could be answered differently.
    const fn retryable(&self) -> bool {
        match self {
            Self::Status { retryable, .. } => *retryable,
            Self::Transport(failure) => failure.is_unanswered(),
        }
    }

    /// The wait before the next send: the provider's, or else the backoff's.
    /// `None` stops: the attempts are spent, or the wait is past the ceiling.
    fn wait(&self, backoff: Option<Duration>, ceiling: Duration) -> Option<Duration> {
        let backoff = backoff?;
        let wait = match self {
            Self::Status { retry_after, .. } => retry_after.unwrap_or(backoff),
            Self::Transport(_) => backoff,
        };
        (wait <= ceiling).then_some(wait)
    }

    fn status(&self) -> Option<u16> {
        match self {
            Self::Status { response, .. } => Some(response.status().as_u16()),
            Self::Transport(_) => None,
        }
    }

    /// The answer the caller reads: the last response, refusal or not, or
    /// the transport's failure.
    fn into_answer(self) -> Result<Response<Body>, SendError> {
        match self {
            Self::Status { response, .. } => Ok(*response),
            Self::Transport(failure) => Err(failure),
        }
    }
}

/// A refusal as rig reads it.
fn report(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> ErrorReport {
    ProviderError::from_http_response(status, String::from_utf8_lossy(body))
        .with_response_headers(Some(headers.clone()))
        .report()
}

/// The wait `report` asks for, from now.
#[expect(
    clippy::disallowed_methods,
    reason = "an HTTP date is a SystemTime and the wait is the time left until it; this crate links no agentsfleet clock"
)]
fn asked(report: &ErrorReport) -> Option<Duration> {
    report.retry_after(SystemTime::now())
}

/// The wait a response's headers name: `retry-after-ms`, or `Retry-After` in
/// seconds or as an HTTP date. A value in no such form names none.
#[must_use]
pub fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    asked(&report(StatusCode::TOO_MANY_REQUESTS, headers, b""))
}

#[cfg(test)]
mod tests;
