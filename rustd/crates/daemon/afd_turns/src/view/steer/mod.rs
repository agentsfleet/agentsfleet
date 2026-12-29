//! An operator's message to a fleet, on the way in.
//!
//! One verb: normalize what a person typed into an event envelope and admit
//! it.
//!
//! # A steer is admitted like every other producer
//!
//! It is not a row this daemon inserts and then hopes a runner notices. It
//! goes through the turn ledger every other producer — webhook, cron,
//! continuation — already goes through, and the turn's event opens
//! when the runner runs it. That is what makes a steer
//! indistinguishable from every other way a run starts, and it is why there
//! is no synthetic-event injection anywhere behind this.
//!
//! # A steer's key is the CALLER's, when the caller has one
//!
//! Every other producer repeats a value across its retries: a delivery id, a
//! scheduler message id, a gate action. A steer has no such value of its own,
//! and for a long time that meant the key was this call's own row identifier —
//! correct for a person pressing send twice, wrong for an API client that
//! never saw its response.
//!
//! Those two are indistinguishable from here. The bytes are identical, so only
//! the caller knows which one it is making, and one request field lets it
//! say which: `operation_id`, repeated across a retry. Present, it is the
//! ledger's `producer_key` and the retry conflicts on
//! `UNIQUE (producer, producer_key)` — answered with the first turn's
//! event, one run, one charge. Absent, the ledger mints one and two identical
//! messages stay two operations.
//!
//! The absent case is a real answer and not a default nobody thought about: a
//! timeout does not prove an operation failed, but neither does it prove one
//! happened, and a human typing in a terminal has no operation to identify.
//!
//! # The key is scoped to the fleet, and a repeat is answered, never re-run
//!
//! `UNIQUE (producer, producer_key)` is global, so the key is
//! `<fleet_id>:<operation_id>` — the composition the webhook producer already
//! uses — and one client's id can never answer with another fleet's event.
//!
//! No path through the insert costs an extra read: the ledger's insert
//! conflicts on a key already held and answers the first row, with the digest
//! and fleet that row holds, and the repeat is checked against those. That is
//! also what closes the race where two sends with one id both reached the
//! insert, and no row deleted in between can make the check pass unchecked.
//! A fleet that stopped taking work still answers a repeat: the ledger's one
//! statement reads the key before it checks status. Only one path looks the key
//! up afterwards: a same-key send racing a spent deployment ceiling, whose
//! insert never ran to meet the first row.
//!
//! The same id with a different payload — another message, or another sender
//! — is refused rather than answered: the first message's event would tell the
//! sender the second one landed.
//!
//! # Announcing is the route's, and best-effort
//!
//! [`Steer::announce`] puts a `turn_admitted` frame on the fleet's live tail
//! so every screen shows the message while it waits for a runner. The route
//! calls it with the words it read, after [`Steer::append`] answered with an
//! intake instant; a repeat has none, because its first send announced it.
//! A frame the queue refuses is logged by the publisher and costs nothing
//! else: the message is durable, and a reload reads it from the ledger.

use crate::{IncomingTurn, Key, PersonSteer, Repeated, RunFacts, Turns};
use af_core::error_code;
use af_core::id::Uuid7;
use afd_api_wire::tail::TailFrame;

use crate::view::error::{Result, operation_conflict};

mod intake;
use intake::{scoped_key, steer_turn};
mod fleet;
pub use fleet::{FLEET_ACTOR_PREFIX, FleetSteer, FleetSteered, fleet_actor, is_fleet_actor};

/// What a refused reuse's warn names as the half that differed: the row sits
/// on another fleet, or it holds another message or sender.
const CONFLICT_CAUSE_FLEET: &str = "fleet";
const CONFLICT_CAUSE_PAYLOAD: &str = "payload";

/// The prefix every operator-driven message carries in its actor.
///
/// Matched as `steer:%` by the onboarding read and grouped on by the
/// dashboard, so this spelling and that pattern must not drift.
pub const ACTOR_PREFIX: &str = "steer:";

/// The actor a machine-driven steer records.
///
/// Every non-human credential collapses to this one category. An `agt_t`
/// api-key carries its creator in `subject`, so attributing the wake to that
/// person would name an uninvolved human — worse than naming nobody, because
/// an actor-shaped assertion would then certify "a person woke this fleet"
/// while automation did.
pub const ACTOR_MACHINE: &str = "steer:api";

/// The actor a person's steer records: [`ACTOR_PREFIX`], then their subject.
///
/// The one place the two are joined, so the route that writes the actor and
/// the members list that names it cannot spell it two ways.
#[must_use]
pub fn steer_actor(subject: &str) -> String {
    format!("{ACTOR_PREFIX}{subject}")
}

/// Whether `actor` is a steer's, a person's or [`ACTOR_MACHINE`].
///
/// The reading side of [`steer_actor`]: only a steer's body names typed words.
#[must_use]
pub fn is_steer_actor(actor: &str) -> bool {
    actor.starts_with(ACTOR_PREFIX)
}

pub mod disposition;

/// What a steer was answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steered {
    /// The event the message became.
    pub turn_id: String,
    /// Where the message went, and the run it joined when folded.
    pub placed: disposition::Placed,
    /// When THIS call admitted the message, or `None` when an
    /// earlier send of the same operation id already had — one field rather
    /// than a flag beside an instant, since a fresh turn always has one
    /// and a repeat never does.
    pub admitted_at: Option<jiff::Timestamp>,
}

impl Steered {
    /// The answer to a repeat: the first send's event, placed as the ledger
    /// sees its fleet now. The ledger keeps no record of where the first send
    /// went, so a repeat after its run ended is placed afresh.
    const fn repeat(turn_id: String, placed: disposition::Placed) -> Self {
        Self {
            turn_id,
            placed,
            admitted_at: None,
        }
    }

    /// Whether an earlier send of the same operation id already admitted it.
    #[must_use]
    pub const fn replayed(&self) -> bool {
        self.admitted_at.is_none()
    }
}

/// The ingress side of the narrative log.
#[derive(Debug, Clone)]
pub struct Steer {
    turns: Turns,
}

impl Steer {
    /// Admits through `turns`.
    #[must_use]
    pub const fn new(turns: Turns) -> Self {
        Self { turns }
    }

    /// Puts one message on the fleet's stream, answering with its event id and
    /// whether an earlier send of the same operation id already admitted it.
    ///
    /// `request_json` is the already-serialized payload; this layer does not
    /// build it, because the shape a producer sends is the producer's
    /// contract and not the ledger's.
    ///
    /// # Errors
    /// Refuses an operation id already admitted with a different message, and
    /// reports a database that would not record the acceptance. A queue that
    /// would not take the append is NOT an error — the message is already
    /// durable and the replay sweeper delivers it, which is exactly the
    /// failure the ledger exists to absorb.
    pub async fn append(
        &self,
        fleet: &Uuid7,
        workspace: &Uuid7,
        actor: &str,
        request_json: &str,
        operation_id: Option<&str>,
    ) -> Result<Steered> {
        let key = operation_id.map(|operation| scoped_key(fleet.as_str(), operation));
        let turn = steer_turn(fleet, workspace, actor, request_json, key.as_deref());
        let active = Some(afd_state::FleetStatus::Active);
        let admitted = match self.turns.admit_under(turn, active).await {
            Ok(admitted) => admitted,
            Err(refused) if refused.is_over_capacity() => {
                // The insert never ran, so no live-run facts came back.
                let queued = disposition::Placed {
                    disposition: disposition::SteerDisposition::Queued,
                    folded_into_turn_id: None,
                };
                return self
                    .repeat_despite(&turn, refused)
                    .await
                    .map(|turn_id| Steered::repeat(turn_id, queued));
            }
            Err(failed) => return Err(failed.into()),
        };
        if admitted.replayed {
            // The insert met a row already under this key: a retry, or a send
            // with the same id that won the race to the insert. Validate before
            // spending a follow-up query on run_facts.
            let stored_id = admitted.stored.id.clone();
            let turn_id = answer_repeat(&turn, admitted.stored)?;
            let run = self.run_facts(fleet, &stored_id).await;
            let placed = disposition::of(&run, actor, stored_id.as_str());
            return Ok(Steered::repeat(turn_id, placed));
        }

        // Hoisted rather than spelled inside the macro: the log bridge
        // duplicates every field expression, and coverage instrumentation
        // scores the dead copy (LOG-HOIST, `.orly/standards/domains/logging.md`).
        let id = admitted.stored.id.as_str();
        {
            let (fleet_id, workspace_id, turn_id, event) =
                (&fleet, &workspace, &id, &"steer_appended");
            tracing::debug!(%fleet_id, %workspace_id, actor, %turn_id, event);
        };
        let run = self.run_facts(fleet, &admitted.stored.id).await;
        Ok(Steered {
            placed: disposition::of(&run, actor, admitted.stored.id.as_str()),
            turn_id: admitted.stored.id.into(),
            admitted_at: Some(admitted.stored.created_at),
        })
    }

    /// What the steer `turn` meets on `fleet`, for its disposition.
    ///
    /// Best-effort, as the label is advisory: the message is already
    /// committed, so a read that fails answers `queued`, which the message
    /// then is or does better than, and is logged rather than refused.
    async fn run_facts(&self, fleet: &Uuid7, turn: &Uuid7) -> RunFacts {
        let pattern = format!("{ACTOR_PREFIX}%");
        let person = PersonSteer {
            machine_actor: ACTOR_MACHINE,
            actor_pattern: &pattern,
        };
        match self.turns.run_facts(fleet, turn, person).await {
            Ok(facts) => facts,
            Err(unread) => {
                let (fleet_id, turn_id, error_code, event) = (
                    fleet.as_str(),
                    turn.as_str(),
                    unread.code().as_str(),
                    &"steer_run_facts_unread",
                );
                tracing::warn!(fleet_id, turn_id, error_code, event);
                RunFacts {
                    live_run: None,
                    earlier_waiting: true,
                }
            }
        }
    }

    /// Puts `frame` on `fleet`'s live tail, best-effort: a queue that will
    /// not take it is logged by the publisher and changes no answer.
    pub async fn announce(&self, fleet: &str, frame: &TailFrame<'_>) {
        let Ok(fleet) = Uuid7::parse(fleet) else {
            // Hoisted out of the macro: `tracing`'s `log` feature compiles an
            // event's fields twice, and llvm-cov reports the dead copy.
            let (event, error_code, reason) = (
                "tail_frame_dropped",
                error_code::INTERNAL_OPERATION_FAILED.as_str(),
                "invalid_fleet_identifier",
            );
            tracing::warn!(event, error_code, reason);
            return;
        };
        let subject = afd_bus::Subject::ThreadItems(fleet);
        let publication = self.turns.streams().publish_frame(&subject, frame).await;
        afd_bus::observe_notification(&subject, publication);
    }

    /// Whether the target already holds this operation. The caller must
    /// still use `append` to check the actor and payload before returning it.
    ///
    /// # Errors
    /// Reports a datastore that could not read the receipt.
    pub async fn has_receipt(&self, target: &Uuid7, operation: &str) -> Result<bool> {
        let key = scoped_key(target.as_str(), operation);
        let stored = self
            .turns
            .find_repeated(crate::Producer::Steer, &key)
            .await?;
        Ok(stored.is_some_and(|turn| turn.fleet == *target))
    }

    /// A capacity refusal, unless the key is a repeat: then its event.
    async fn repeat_despite(
        &self,
        turn: &IncomingTurn<'_>,
        refused: crate::Error,
    ) -> Result<String> {
        despite(self.repeat_of(turn).await, refused)
    }

    /// The first turn's event for a keyed steer with the same payload,
    /// looked up for the paths that never reached the insert.
    async fn repeat_of(&self, turn: &IncomingTurn<'_>) -> Result<Option<String>> {
        let Key::Repeated(key) = turn.key else {
            return Ok(None);
        };
        self.turns
            .find_repeated(turn.producer, key)
            .await?
            .map(|repeated| answer_repeat(turn, repeated))
            .transpose()
    }
}

/// What a capacity refusal answers once the repeat lookup has run.
///
/// A key whose row exists only after the budget check is a send racing its
/// own retry, which no fixed test sequence reaches. The decision is kept
/// apart from the lookup so every outcome is still tested.
fn despite(repeat: Result<Option<String>>, refused: crate::Error) -> Result<String> {
    match repeat {
        Ok(Some(id)) => Ok(id),
        Err(conflict) if conflict.is_operation_conflict() => Err(conflict),
        // New work, an unkeyed send, or a lookup that failed too: the
        // refusal the caller retries against stands.
        _new_work => Err(refused.into()),
    }
}

/// The row a steer's key already holds, as this caller's answer: its event when
/// the payload and fleet are this caller's, a conflict otherwise.
///
/// The digest covers actor, workspace and body (`IncomingTurn::payload_digest`),
/// so a different person reusing the id is a conflict too, never a read of
/// somebody else's event; and a row some other fleet holds under this key is
/// refused the same way rather than answered.
fn answer_repeat(turn: &IncomingTurn<'_>, repeated: Repeated) -> Result<String> {
    let cause = if repeated.fleet != *turn.fleet {
        CONFLICT_CAUSE_FLEET
    } else if repeated.digest != turn.payload_digest() {
        CONFLICT_CAUSE_PAYLOAD
    } else {
        return Ok(repeated.id.into());
    };
    // A client that reused its own id is a defect somebody should see; the
    // refusal itself logs at debug like every other caller fault. The cause is
    // a fixed word, so the warn never carries the message or the key.
    let code = error_code::AGENTSFLEET_OPERATION_CONFLICT.as_str();
    let fleet_id = turn.fleet;
    let turn_id = repeated.id.as_str();
    {
        let (error_code, event) = (&code, &"steer_operation_conflict");
        tracing::warn!(error_code, %fleet_id, %turn_id, cause, event);
    };
    Err(operation_conflict())
}

#[cfg(test)]
mod tests;
