//! What a delivery attempt is worth, and which poster gets the job.
//!
//! # Three verdicts, because a caller does three different things
//!
//! A boolean would collapse the two failures that matter most to tell apart:
//! a 429 is worth retrying in a moment and a `channel_not_found` never will
//! be. Retrying the second costs the vendor three requests and the operator a
//! log line per attempt, and still ends where it started.
//!
//! # Dispatch is a match over a closed enum, not a registry lookup
//!
//! The job's provider string is parsed to a [`Provider`] once and the match
//! over it is total, so a connector added to the enum without a poster does
//! not compile: adding a connector is one more arm, with the compiler holding
//! that instead of a reviewer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::delivery::Outgoing;
use afd_app::Provider;
use backon::Retryable as _;
use tokio_util::sync::CancellationToken;
use tracing::Instrument as _;

/// What one delivery attempt was worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The destination has the answer. Stamp it delivered and move on.
    Delivered,
    /// It might work later: a rate limit, a 5xx, a transport failure, a
    /// deadline. Worth another attempt on the backoff schedule.
    Retryable,
    /// Retryable, with a vendor-supplied `Retry-After` delay hint.
    RetryAfter(Duration),
    /// It will not work later: a revoked token, a channel that is gone, a
    /// scope that was never granted, a job this daemon cannot route. Retrying
    /// spends the vendor's budget and the operator's attention for nothing.
    Permanent,
}

impl Verdict {
    /// Whether another attempt may succeed.
    #[must_use]
    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::Retryable | Self::RetryAfter(_))
    }

    /// The vendor's `Retry-After` hint, when one was carried.
    #[must_use]
    pub const fn retry_after(self) -> Option<Duration> {
        match self {
            Self::RetryAfter(wait) => Some(wait),
            Self::Delivered | Self::Retryable | Self::Permanent => None,
        }
    }
}

/// Whether an earlier attempt at this answer might already have landed.
///
/// A transport failure, or a deadline that fires after the vendor wrote the
/// message, reads exactly like a post that never arrived. Only the first
/// attempt of an answer's first cycle is sure nothing went before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
    /// Nothing was tried before: post.
    First,
    /// Something may have landed: a poster that can ask looks first.
    Repeat,
}

impl Attempt {
    /// The attempt a delivery cycle opens with, from the count the ledger
    /// recorded for it.
    ///
    /// Only a count of exactly one is a first cycle. `None` — a row already
    /// delivered, or a ledger that did not answer — is not known to be first,
    /// so it looks before posting.
    #[must_use]
    pub const fn opening(cycles: Option<i64>) -> Self {
        match cycles {
            Some(1) => Self::First,
            _repeat_or_unknown => Self::Repeat,
        }
    }
}

/// Something that can put one answer in front of a person.
///
/// A trait rather than a concrete poster because the retry tests grade the
/// worker's RETRY behaviour, and proving what happens after three 5xx needs a
/// destination that answers 5xx on demand. Async-in-trait rather than a boxed
/// future: the worker takes its poster as a type parameter, so nothing here
/// needs object safety and no allocation happens per delivery.
pub trait Deliver: Send + Sync {
    /// Attempts delivery once.
    ///
    /// Infallible by signature, which is the contract: everything that can go
    /// wrong with a vendor call is one of the three verdicts, and a poster that
    /// could return `Err` would push the decision of what to do about it into
    /// the worker's loop — where the answer would have to be invented again per
    /// provider.
    fn deliver(&self, job: &Outgoing) -> impl Future<Output = Verdict> + Send;

    /// Attempts delivery again, when an earlier attempt may have landed
    /// without its verdict saying so.
    ///
    /// Defaults to [`Self::deliver`]: a destination that cannot be asked what
    /// it already holds is posted to again, at least once over at most once.
    /// A poster that CAN ask overrides this to look before it posts.
    fn redeliver(&self, job: &Outgoing) -> impl Future<Output = Verdict> + Send {
        self.deliver(job)
    }
}

/// Every provider's poster, held together so the worker takes one value.
///
/// A struct with a field per provider rather than a map: the set is closed, the
/// lookup is a field access, and a provider whose poster was forgotten is a
/// missing field rather than a `None` at runtime.
#[derive(Debug, Default)]
pub struct Posters<S, G = S, L = S, J = S, Z = S> {
    /// Where a Slack answer goes.
    pub slack: S,
    /// Where a GitHub PR/issue comment answer goes.
    pub github: G,
    /// Where a Linear issue comment answer goes.
    pub linear: L,
    /// Where a Jira Cloud issue comment answer goes.
    pub jira: J,
    /// Where a Zoho Desk ticket comment answer goes.
    pub zoho: Z,
}

impl<P: Clone> Posters<P, P, P, P, P> {
    /// Uses one poster for all five providers (convenient for lane/worker tests).
    #[must_use]
    pub fn uniform(poster: P) -> Self {
        Self {
            slack: poster.clone(),
            github: poster.clone(),
            linear: poster.clone(),
            jira: poster.clone(),
            zoho: poster,
        }
    }
}

/// Routes one job to the poster for its provider.
///
/// Exhaustive over [`Provider`] so every shipped connector has a typed poster
/// with zero placeholder arms (`M269_002` §2). Returns [`Verdict::Permanent`]
/// only when `job.provider` names no shipped connector.
pub async fn dispatch<S, G, L, J, Z>(
    posters: &Posters<S, G, L, J, Z>,
    job: &Outgoing,
    attempt: Attempt,
) -> Verdict
where
    S: Deliver,
    G: Deliver,
    L: Deliver,
    J: Deliver,
    Z: Deliver,
{
    let Some(provider) = Provider::parse(&job.provider) else {
        return unroutable(job, "unknown_provider");
    };
    let provider_id = provider.id();
    async {
        match (provider, attempt) {
            (Provider::Slack, Attempt::First) => posters.slack.deliver(job).await,
            (Provider::Slack, Attempt::Repeat) => posters.slack.redeliver(job).await,
            (Provider::GitHub, Attempt::First) => posters.github.deliver(job).await,
            (Provider::GitHub, Attempt::Repeat) => posters.github.redeliver(job).await,
            (Provider::Linear, Attempt::First) => posters.linear.deliver(job).await,
            (Provider::Linear, Attempt::Repeat) => posters.linear.redeliver(job).await,
            (Provider::Jira, Attempt::First) => posters.jira.deliver(job).await,
            (Provider::Jira, Attempt::Repeat) => posters.jira.redeliver(job).await,
            (Provider::Zoho, Attempt::First) => posters.zoho.deliver(job).await,
            (Provider::Zoho, Attempt::Repeat) => posters.zoho.redeliver(job).await,
            // Hosted MCP servers and Pushover have no inbound-event outbound reply thread.
            (Provider::Hosted(_) | Provider::Pushover, _attempt) => {
                unroutable(job, "no_poster_for_provider")
            }
        }
    }
    .instrument(tracing::info_span!(
        "app.outbound.deliver",
        provider = provider_id
    ))
    .await
}

/// Offers one job to its poster until an attempt is terminal.
///
/// A free function rather than a [`crate::Worker`] method, because the retry
/// POLICY has nothing to do with the worker's state — it needs the posters, the
/// job and the token, and none of the claim, the lane or the loop. That is
/// also what makes it gradeable: the retry tests ask what a vendor sees after
/// three 5xx, and a test can answer that without a database.
///
/// The loop AND the schedule are `backon`'s — see [`crate::retry`] on why this
/// one has no adapter. `when` is what makes the retry mean something twice
/// over: a permanent verdict is not retried, because it will refuse the same
/// way in 800 milliseconds; and a cancelled token is not retried, because the
/// attempt in flight is the last thing this process owes.
///
/// `opening` is the cycle's first attempt; every retry after it is an
/// [`Attempt::Repeat`], because the attempt it follows may have landed.
pub async fn deliver_with_retry<S, G, L, J, Z>(
    posters: &Posters<S, G, L, J, Z>,
    job: &Outgoing,
    token: &CancellationToken,
    opening: Attempt,
) -> Verdict
where
    S: Deliver,
    G: Deliver,
    L: Deliver,
    J: Deliver,
    Z: Deliver,
{
    deliver_with_policy(
        posters,
        job,
        token,
        opening,
        crate::retry::RetryPolicy::DEFAULT,
    )
    .await
}

/// Delivers with the deployment's checked inline retry budget.
pub async fn deliver_with_policy<S, G, L, J, Z>(
    posters: &Posters<S, G, L, J, Z>,
    job: &Outgoing,
    token: &CancellationToken,
    opening: Attempt,
    policy: crate::retry::RetryPolicy,
) -> Verdict
where
    S: Deliver,
    G: Deliver,
    L: Deliver,
    J: Deliver,
    Z: Deliver,
{
    let tried = AtomicBool::new(false);
    let attempt = async || {
        let this = if tried.swap(true, Ordering::Relaxed) {
            Attempt::Repeat
        } else {
            opening
        };
        match dispatch(posters, job, this).await {
            Verdict::Delivered => Ok(()),
            // The verdict rides the `Err` so `when` can read it: `backon`
            // decides from the failure value, and collapsing the two failures
            // to one would retry a revoked token three times.
            other @ (Verdict::Retryable | Verdict::RetryAfter(_) | Verdict::Permanent) => {
                Err(other)
            }
        }
    };

    attempt
        .retry(policy.schedule())
        .when(|verdict: &Verdict| {
            verdict.is_retryable()
                && !token.is_cancelled()
                && verdict
                    .retry_after()
                    .is_none_or(|wait| wait <= policy.max_inline_delay())
        })
        .notify(|verdict: &Verdict, delay: Duration| {
            // Hoisted: see the `tracing` note in the workspace Cargo.toml.
            let provider = job.provider.as_str();
            let delay_ms = delay.as_millis();
            {
                let event = &"outbound_delivery_retrying";
                tracing::debug!(provider, delay_ms, ?verdict, event);
            };
        })
        .await
        .map_or_else(|verdict| verdict, |()| Verdict::Delivered)
}

/// Logs a job nothing can deliver and calls it permanent.
///
/// The event name stays fixed so dashboards and alerts keep matching
/// (LOG-RENAME, `.orly/standards/domains/logging.md`), and `reason` is what separates the
/// two cases it covers — a provider no connector answers to, and one that
/// connects but has no answer surface yet.
fn unroutable(job: &Outgoing, reason: &'static str) -> Verdict {
    // Hoisted: see the `tracing` note in the workspace Cargo.toml.
    let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
    let provider = job.provider.as_str();
    let fleet_id = job.fleet_id.as_str();
    {
        let event = &"outbound_unknown_provider";
        tracing::warn!(error_code, provider, fleet_id, reason, event);
    };
    Verdict::Permanent
}

#[cfg(test)]
mod tests;
