//! Putting a verified delivery on the fleet's stream, at most once.
//!
//! # A Postgres row is the idempotency boundary
//!
//! The idempotency boundary for an inbound delivery is the turn ledger's
//! `(producer, producer_key)` unique index. The row does not expire, so a
//! sender retrying late still deduplicates, and it commits with the delivery
//! it protects.
//!
//! No event is opened on `thread.turns` here, for the reason
//! `afd_turns::view::steer` states about its own path: the row appears when the
//! runner runs the event, and a daemon that inserted one at ingress would
//! be racing its own runner to describe the same event.
//!
//! # Why the key is `{fleet}:{source}:{provider event id}`
//!
//! Per fleet, because one App delivery fans out to every subscribed fleet and
//! each of them must run: a key on the provider's id alone would let the
//! first fleet's turn silence all the others. Per source, because the
//! per-source routes identify a delivery by its body's hash, and two sources
//! on one fleet may send identical bytes: each is its own event. Per provider event id,
//! because that is the value a sender REPEATS when it retries — a random id
//! minted here would make every retry a new event, which is the duplicate run
//! the key exists to prevent.
//!
//! # The two surfaces are two producers, not two windows
//!
//! [`Surface`] used to choose a claim's expiry: a day for the per-fleet
//! routes and three for the App ingress, because an operator may press
//! Redeliver in a provider's own delivery log for three days. A ledger row
//! does not expire, so there is no window to choose and no Redeliver that can
//! outlive one. What the surface still decides is WHICH producer the row
//! records, which keeps a per-fleet delivery and an App fan-out to the same
//! fleet from deduplicating against each other.

use af_wire::turn::TurnKind;
use afd_turns::{Admitted, IncomingTurn, Key, Producer, Reply};

use crate::Ingress;
use crate::binding::Binding;
use crate::error::Result;

/// Which ingress surface took a delivery.
///
/// Carried as an argument rather than a field of [`Delivery`] because it is
/// not part of what the stream records — it decides only which producer the
/// ledger row is attributed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The per-fleet routes, whose URL named the fleet.
    Fleet,
    /// The App ingress, which fanned one delivery out to its subscribers.
    App,
}

impl Surface {
    /// The producer a delivery on this surface is recorded as.
    const fn producer(self) -> Producer {
        match self {
            Self::Fleet => Producer::Webhook,
            Self::App => Producer::WebhookApp,
        }
    }
}

/// One verified delivery, reduced to what the stream carries.
///
/// Borrowed rather than owned: every field is a slice of something the handler
/// already holds, and the append reads them once. A struct rather than four
/// positional arguments because two of them are `&str` that a call site could
/// swap without the compiler noticing.
#[derive(Debug, Clone, Copy)]
pub struct Delivery<'d> {
    /// The sender's own identifier for this delivery, repeated across retries.
    ///
    /// GitHub's `x-github-delivery`, Svix's `svix-id`, Slack's `event_id`.
    /// Never minted here — see the module note.
    pub event_id: &'d str,
    /// Who the history records as having woken the fleet.
    pub actor: &'d str,
    /// The digest a fleet's authored prose reasons over.
    pub request_json: &'d str,
}

impl Ingress {
    /// Admits one verified delivery, at most once however often it arrives.
    ///
    /// Answers what the intake did: the event's logical id, and whether an
    /// earlier call already admitted it. A caller answers 2xx either way — a
    /// provider redelivering a delivery this daemon already holds has nothing
    /// to fix, and a non-2xx would only earn another retry.
    ///
    /// # Errors
    /// Reports a database that would not record the acceptance. A queue that
    /// would not take the entry is NOT an error: the delivery is durable and
    /// the replay sweeper delivers it, which is the whole reason acceptance
    /// moved to Postgres.
    pub async fn deliver(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
    ) -> Result<Admitted> {
        self.deliver_with_reply(surface, binding, delivery, None)
            .await
    }

    /// Admits one verified delivery with an optional outbound reply target
    /// (`reply_provider`, `reply_address`) so settled answers post back to the
    /// originating thread, PR, issue, or ticket (`M269_002` §1).
    ///
    /// # Errors
    /// Reports a database that would not record the acceptance.
    pub async fn deliver_with_reply(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
        reply: Option<(&'static str, &str)>,
    ) -> Result<Admitted> {
        let fleet = binding.fleet();
        let workspace = binding.workspace();
        let key = format!("{fleet}:{}:{}", binding.source(), delivery.event_id);
        let reply = match reply {
            Some((connector, address)) => Reply::To { connector, address },
            None => Reply::None,
        };
        let admitted = self
            .turns
            .admit(IncomingTurn {
                producer: surface.producer(),
                key: Key::Repeated(&key),
                fleet,
                workspace,
                actor: delivery.actor,
                event_type: TurnKind::Webhook,
                request_json: delivery.request_json,
                reply,
                sender_id: None,
            })
            .await?;

        // Hoisted rather than spelled inside the macro: the log bridge
        // duplicates every field expression and coverage instrumentation
        // scores the dead copy (LOG-HOIST, `.orly/standards/domains/logging.md`).
        let turn_id = admitted.stored.id.as_str();
        let replayed = admitted.replayed;
        let source = binding.source();
        {
            let (fleet_id, workspace_id, event) =
                (&fleet, &workspace, &"webhook_delivery_appended");
            tracing::info!(%fleet_id, %workspace_id, source, %turn_id, replayed, event);
        };
        Ok(admitted)
    }
}
