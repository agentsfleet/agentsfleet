//! One delivery cycle of a claimed job and its final delivered stamp.

use crate::delivery::{AbandonReason, Claimed};
use crate::poster::{Attempt, Deliver, Verdict, deliver_with_policy};

use super::{EVENT_ATTEMPT_COUNT_FAILED, EVENT_DELIVERED, EVENT_STAMP_FAILED, Inner};

impl<S, G, L, J, Z> Inner<S, G, L, J, Z>
where
    S: Deliver + 'static,
    G: Deliver + 'static,
    L: Deliver + 'static,
    J: Deliver + 'static,
    Z: Deliver + 'static,
{
    /// One delivery cycle of a claimed job.
    ///
    /// The attempt count is recorded first while failure is still one of the
    /// endings, so permanently refused rows keep an accurate tally.
    pub(super) async fn deliver(&self, job: &Claimed) {
        // A row naming no connector this build knows has no poster to try.
        if afd_connector::Provider::parse(&job.outgoing.provider).is_none() {
            crate::abandon::delivery(&self.database, job, AbandonReason::Unaddressable).await;
            return;
        }
        let attempts = match crate::delivery::count_attempt(&self.database, job).await {
            Ok(Some(counted)) => Some(counted),
            // Another holder took the row: posting it now would send the
            // answer twice, or beside a later answer to the same workspace.
            Ok(None) => {
                Self::lapsed(job, "count");
                return;
            }
            // The answer is owed to a person and the count is bookkeeping, so
            // an unanswered count is reported and the delivery goes ahead;
            // the renewals below still stop it before its claim can lapse.
            Err(failure) => {
                crate::worker::report(EVENT_ATTEMPT_COUNT_FAILED, &failure);
                None
            }
        };
        let opening = Attempt::opening(attempts);
        let verdict = tokio::select! {
            verdict = deliver_with_policy(&self.posters, &job.outgoing, &self.token, opening, self.retries) => Ok(verdict),
            lost = self.renewing(job) => Err(lost),
        };
        let verdict = match verdict {
            Ok(verdict) => verdict,
            // The claim lapsed, or may have: another holder may be posting it.
            Err(lost) => {
                Self::lapsed(job, lost);
                return;
            }
        };
        match verdict {
            Verdict::Delivered => self.stamp_delivered(job, attempts).await,
            Verdict::Permanent => {
                crate::abandon::delivery(&self.database, job, AbandonReason::Refused).await;
            }
            Verdict::Retryable => self.fail(job, attempts).await,
        }
    }

    /// Records that a destination took this answer.
    ///
    /// A failure here leaves the row claimed and unstamped; the claim lapses
    /// and the next holder posts it again. That costs a duplicate message in a
    /// thread; the opposite error — marking delivered what was not — loses the
    /// answer silently.
    async fn stamp_delivered(&self, job: &Claimed, attempts: Option<i64>) {
        match crate::delivery::stamp_delivered(&self.database, job).await {
            Ok(true) => {}
            Ok(false) => {
                Self::lapsed(job, "stamp");
                return;
            }
            Err(failure) => {
                crate::worker::report(EVENT_STAMP_FAILED, &failure);
                return;
            }
        }
        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let provider = job.outgoing.provider.as_str();
        let fleet_id = job.outgoing.fleet_id.as_str();
        // The turn this answer belongs to. Every other layer stamps it, and a
        // delivery line that names only the fleet cannot be joined back to the
        // turn a reader is tracing — nor tell two turns of one fleet apart.
        let agentsfleet_turn_id = job.outgoing.turn_id.as_str();
        {
            let event = &EVENT_DELIVERED;
            tracing::debug!(provider, fleet_id, agentsfleet_turn_id, attempts, event);
        };
    }
}
