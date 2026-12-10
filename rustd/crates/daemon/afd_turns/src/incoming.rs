//! What a producer asks the ledger for: who is asking, what the work is keyed
//! on, where its answer goes, and the digest a retry is checked against.

use af_core::id::Uuid7;
use af_crypto::digest::Sha256;
use af_wire::turn::TurnKind;

/// Who is asking a fleet to run something.
///
/// A closed set rather than a caller-supplied string: the spelling lands in
/// the `producer` column and is half of the dedup key, so two call sites
/// spelling one producer two ways would let a retry through as new work, and
/// two producers sharing a spelling would silently dedup against each other.
/// An enum owned by the table's owner is what makes both impossible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Producer {
    /// An operator's message, keyed `<fleet_id>:<operation_id>` when the caller
    /// names its operation and minted per call when it does not.
    Steer,
    /// A signed delivery to one fleet's own route, keyed by the sender's
    /// delivery id.
    Webhook,
    /// A provider App's delivery, fanned out to every subscribed fleet and
    /// keyed per fleet by the sender's delivery id.
    WebhookApp,
    /// A schedule fire, keyed by the scheduler's message id.
    ScheduleFire,
    /// A one-shot PostgreSQL timer fire, keyed by `<timer_id>:<fired_count>`.
    TimerFire,
    /// A person's answer to a run's question, keyed by the question gate's
    /// action. Its runs resume the asking turn's checkpoint.
    QuestionAnswer,
    /// Native task continuation, keyed by its task/generation/wake identity.
    DurableTaskContinuation,
    /// Native task stop report queued for the fleet's chat, keyed `<task id>:<generation>`.
    DurableTaskReport,
    /// A chat mention of the bot, keyed by the provider's own event id, which
    /// the provider signs and repeats on every retry.
    SlackMention,
    /// An initial task prompt queued when a parent lane spawns a subagent child.
    SubagentInvoke,
    /// A cross-lane message or settlement notice delivered between lanes in a subagent tree.
    SubagentMessage,
}

impl Producer {
    /// Proactive producers whose turns carry no originating chat thread and
    /// therefore fall back to a fleet's configured output destination when
    /// `reply_provider` is `NULL`.
    pub const PROACTIVE_OUTPUT: [&str; 5] = [
        Self::ScheduleFire.as_str(),
        Self::TimerFire.as_str(),
        Self::Webhook.as_str(),
        Self::WebhookApp.as_str(),
        Self::DurableTaskReport.as_str(),
    ];

    /// The stored spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steer => "steer",
            Self::Webhook => "webhook",
            Self::WebhookApp => "webhook_app",
            Self::ScheduleFire => "schedule_fire",
            Self::TimerFire => "timer_fire",
            Self::QuestionAnswer => "question_answer",
            Self::DurableTaskContinuation => "durable_task_continuation",
            Self::DurableTaskReport => "durable_task_report",
            Self::SlackMention => "slack_mention",
            Self::SubagentInvoke => "subagent_invoke",
            Self::SubagentMessage => "subagent_message",
        }
    }

    /// Whether a caller chooses this producer's key.
    ///
    /// Only a steer's is: its operation id is whatever the client sent, so a
    /// different payload under it is that client's mistake, which the steer
    /// refuses and logs as its own. Every other key is repeated by a sender
    /// this daemon trusts, and a payload that changed under one is a deploy
    /// that renders it differently.
    #[must_use]
    pub const fn is_caller_keyed(self) -> bool {
        matches!(self, Self::Steer)
    }
}

/// What a producer is deduplicated on.
///
/// Two states rather than an `Option<&str>` and a comment, because the two
/// mean opposite things and a caller passing the wrong one is a correctness
/// bug either way: `Repeated` promises the value comes back unchanged on a
/// retry, and `Unrepeatable` promises there is no such value. An `Option`
/// would let a caller that HAS a delivery id pass `None` by omission and
/// silently lose deduplication for that producer.
#[derive(Debug, Clone, Copy)]
pub enum Key<'a> {
    /// The value this producer repeats across its retries — a delivery id, a
    /// scheduler message id, a gate action. Composed by the caller, because
    /// which field of which envelope is the sender's idempotency key is the
    /// envelope's to define.
    Repeated(&'a str),
    /// This producer has no value that survives a retry, so the ledger mints
    /// one. A person pressing send twice means two messages; there is nothing
    /// to deduplicate against and pretending otherwise would silently drop
    /// the second.
    Unrepeatable,
}

impl<'a> Key<'a> {
    pub(crate) const fn as_option(self) -> Option<&'a str> {
        match self {
            Self::Repeated(key) => Some(key),
            Self::Unrepeatable => None,
        }
    }
}

/// Where the answer to a unit of work goes, as its producer states it.
///
/// Three states rather than an `Option`, for the reason [`Key`] gives: a
/// continuation neither owns a reply surface nor lacks one — it answers where
/// the event it resumes would have — and folding that into `None` would lose a
/// thread's answer the moment a run waited on a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply<'a> {
    /// This producer owns no reply surface, so no answer is ever owed.
    None,
    /// The producer's own reply surface.
    To {
        /// The connector whose poster delivers the answer. `&'static` on
        /// purpose: only a constant such as `afd_connector::Provider::id()`
        /// can supply it, so a string resolved at run time — a run's model
        /// provider, the defect this field exists to end — cannot be recorded
        /// as a destination.
        connector: &'static str,
        /// An address only that connector's poster reads.
        address: &'a str,
    },
    /// The destination of an earlier event in the same workspace, copied
    /// inside the turn's own statement so no read can race the write: a
    /// continuation's from the event it resumes, a fleet's steer from the
    /// event its sender was running.
    Inherit {
        /// The id of the event whose destination is copied: its turn row's
        /// `UUIDv7`. An event recorded with no destination copies none.
        turn_id: &'a Uuid7,
    },
}

/// One unit of work a producer asks a fleet to run.
///
/// Borrowed throughout: every field is a slice of something the caller holds
/// and the ledger reads each once.
#[derive(Debug, Clone, Copy)]
pub struct IncomingTurn<'a> {
    /// Who is asking.
    pub producer: Producer,
    /// What this unit of work is deduplicated on.
    pub key: Key<'a>,
    /// The fleet to run it.
    pub fleet: &'a Uuid7,
    /// The workspace the fleet belongs to.
    pub workspace: &'a Uuid7,
    /// Who the history records as having woken the fleet.
    pub actor: &'a str,
    /// How the event entered the system.
    pub event_type: TurnKind,
    /// The trigger payload, already serialized.
    pub request_json: &'a str,
    /// Where the answer goes. No default: every producer states it, so one
    /// added later cannot forget the question.
    pub reply: Reply<'a>,
    /// Optional sender identifier matched against armed `cancel_condition = 'sender'`
    /// timers on the same thread during turn admission.
    pub sender_id: Option<&'a Uuid7>,
}

/// Opens a stated destination's parts in the payload digest.
const DIGEST_REPLY_TO: &str = "reply_to";

/// Opens an inherited destination's parts in the payload digest.
const DIGEST_REPLY_INHERIT: &str = "reply_inherit";

impl IncomingTurn<'_> {
    /// The digest a producer key is checked against on a retry.
    ///
    /// Over the fields that make the event what it is — actor, type,
    /// workspace, body and destination — and not the instant, which a retry
    /// legitimately re-stamps. A NUL between parts, so two fields cannot slide
    /// into each other and hash the same.
    ///
    /// [`Reply::None`] adds nothing, so every row admitted before destinations
    /// existed keeps the digest it was stored with and a retry of one is not
    /// logged as drift. The other two open with a distinct tag, so a stated
    /// address can never hash like an inherited event id.
    #[must_use]
    pub fn payload_digest(&self) -> String {
        let mut hasher = Sha256::new();
        let mut absorb = |part: &str| {
            hasher.update(part.as_bytes());
            hasher.update(&[0u8]);
        };
        for part in [
            self.actor,
            self.event_type.as_str(),
            self.workspace.as_str(),
            self.request_json,
        ] {
            absorb(part);
        }
        match self.reply {
            Reply::None => {}
            Reply::To { connector, address } => {
                [DIGEST_REPLY_TO, connector, address]
                    .into_iter()
                    .for_each(absorb);
            }
            Reply::Inherit { turn_id } => {
                [DIGEST_REPLY_INHERIT, turn_id.as_str()]
                    .into_iter()
                    .for_each(absorb);
            }
        }
        hex::encode(hasher.finish())
    }
}
