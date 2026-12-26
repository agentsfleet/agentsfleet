//! One line a fleet says in its event's thread before it answers.
//!
//! ```text
//!   runner ──► messages verb ──► Interim (fenced, counted, scrubbed)
//!                                   │
//!                                   ▼
//!                             Interjector ──► SlackPoster, marker part N ──► thread
//! ```
//!
//! # The worker's poster, never the worker's queue
//!
//! The run waits for the verdict, so the line lands before the answer the same
//! run owes later — ordering the queue would otherwise have to restore. And the
//! queue's ledger keys an answer by its event: a line riding it would be
//! receipted and stamped as the answer, and the answer itself would then read
//! as already delivered. Posting here, through [`deliver_with_retry`] and the
//! same poster, keeps the retry and the vendor handling identical without
//! touching that ledger.
//!
//! # Every line carries its own marker part
//!
//! Every attempt asks the thread whether its marker is already there, the
//! first one too: a call retried after its post landed and its record did not
//! is a new [`Interjector::interject`] for a line the thread already holds.
//! The answer's marker names the fleet and the event; each line is stamped as
//! an interim line and adds its run and its call's number there
//! (`afd_connector::slack::Part`), so a repeat of a line finds only that line,
//! a reassigned run's first line is not the dead run's, and a repeat of the
//! answer is never silenced by one. A check that cannot read the thread
//! posts, so the look never silences a line.
//!
//! # A line is posted as literal text
//!
//! A steered line could otherwise page the channel up to eight times a run.
//! The poster escapes every text it sends (`crate::slack`), so a line is handed
//! over as the fleet wrote it and escaped exactly once.

use std::time::Duration;

use crate::delivery::Outgoing;
use af_core::id::Uuid7;
use afd_connector::Provider;
use afd_connector::slack::{ChannelTarget, Part};
use tokio_util::sync::CancellationToken;

use crate::poster::{Attempt, Deliver, Posters, Verdict, deliver_with_retry};
pub use crate::slack::ChannelResolveFailure;
use crate::slack::SlackPoster;

/// Logged once per line, delivered or not; the text is never logged.
const EVENT_POSTED: &str = "fleet_message_posted";

/// One line, fenced, counted and scrubbed by the run plane, ready to post.
///
/// Owned, because it is built once from what the plane read and moved into the
/// job the poster takes. Each attempt still copies the fleet and event into
/// its own marker, as an answer's attempt does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interim {
    /// Which connector carries it.
    pub provider: Provider,
    /// Where that connector posts it, as the event's producer recorded it.
    pub destination: String,
    /// The workspace that owns the fleet.
    pub workspace_id: Uuid7,
    /// The organization whose connected app grant pays for it.
    pub tenant_id: Uuid7,
    /// The fleet that is speaking.
    pub fleet_id: Uuid7,
    /// The event whose thread it lands in.
    pub turn_id: Uuid7,
    /// The run that said it, whose call `part` names.
    pub run_id: Uuid7,
    /// What to say, already scrubbed of the fleet's secret values.
    pub text: String,
    /// The number of the run's call that says it, from one: a retry of the
    /// call names the same part.
    pub part: u64,
}

/// Posts interim lines through the Slack poster the outbound worker uses.
#[derive(Debug)]
pub struct Interjector {
    slack: SlackPoster,
}

impl Interjector {
    /// Posts through `slack`.
    #[must_use]
    pub const fn new(slack: SlackPoster) -> Self {
        Self { slack }
    }

    /// Resolves a validated proactive Slack channel target against the
    /// workspace's connected Slack bot under `deadline` before posting.
    ///
    /// # Errors
    /// Returns [`ChannelResolveFailure`] when Slack is not connected, the app
    /// is not in the channel, channel-read scopes are missing, or Slack is
    /// unreachable.
    pub async fn resolve_slack_channel(
        &self,
        tenant_id: &Uuid7,
        target: &ChannelTarget,
        deadline: Duration,
    ) -> Result<String, ChannelResolveFailure> {
        self.slack
            .resolve_channel_target(tenant_id, target, deadline)
            .await
    }

    /// Posts `interim`, retried as an answer is, and answers whether the
    /// thread has it.
    ///
    /// `false` covers a refusal and a vendor that stayed down through every
    /// attempt: the run goes on either way, and its report still carries the
    /// answer.
    pub async fn interject(&self, interim: Interim) -> bool {
        let Interim {
            provider,
            destination,
            workspace_id,
            tenant_id,
            fleet_id,
            turn_id,
            run_id,
            text,
            part,
        } = interim;
        // An interjection posts directly and is never owed or claimed.
        let job = Outgoing {
            provider: provider.id().to_owned(),
            destination,
            workspace_id,
            tenant_id,
            fleet_id,
            turn_id,
            answer: text,
        };
        let posters = Posters {
            slack: Line {
                slack: &self.slack,
                part: Part {
                    run_id: run_id.into(),
                    line: part,
                },
            },
            github: NoInterim,
            linear: NoInterim,
            jira: NoInterim,
            zoho: NoInterim,
        };
        // Never `Attempt::First`: the call may be a retry whose first post
        // landed, and only the thread knows.
        let verdict =
            deliver_with_retry(&posters, &job, &CancellationToken::new(), Attempt::Repeat).await;
        let delivered = verdict == Verdict::Delivered;
        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let fleet_id = job.fleet_id.as_str();
        let agentsfleet_turn_id = job.turn_id.as_str();
        let bytes = job.answer.len();
        {
            let event = &EVENT_POSTED;
            tracing::info!(fleet_id, agentsfleet_turn_id, part, delivered, bytes, event);
        };
        delivered
    }
}

/// Non-Slack connectors do not post interim lines.
struct NoInterim;

impl Deliver for NoInterim {
    fn deliver(&self, _job: &Outgoing) -> impl Future<Output = Verdict> + Send {
        std::future::ready(Verdict::Permanent)
    }
}

/// The Slack poster, posting under one line's marker part.
#[derive(Debug)]
struct Line<'p> {
    slack: &'p SlackPoster,
    part: Part,
}

impl Deliver for Line<'_> {
    fn deliver(&self, job: &Outgoing) -> impl Future<Output = Verdict> + Send {
        self.slack.deliver_part(job, Some(&self.part))
    }

    fn redeliver(&self, job: &Outgoing) -> impl Future<Output = Verdict> + Send {
        self.slack.redeliver_part(job, Some(&self.part))
    }
}

#[cfg(test)]
mod tests {
    use af_core::id::Uuid7;

    use super::{Deliver as _, NoInterim, Outgoing, Verdict};

    #[tokio::test]
    async fn non_slack_interim_delivery_answers_permanent() {
        let id =
            Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011").unwrap_or_else(|_| unreachable!());
        let job = Outgoing {
            provider: "github".to_owned(),
            destination: "dest".to_owned(),
            workspace_id: id.clone(),
            tenant_id: id.clone(),
            fleet_id: id.clone(),
            turn_id: id,
            answer: "hi".to_owned(),
        };
        assert_eq!(NoInterim.deliver(&job).await, Verdict::Permanent);
    }
}
