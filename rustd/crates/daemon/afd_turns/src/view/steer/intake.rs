//! A steer builds one scoped ledger key and the same turn on every attempt.

use crate::{IncomingTurn, Key, Producer, Reply};
use af_core::id::Uuid7;
use af_wire::turn::TurnKind;

/// Joins the fleet to the caller's operation id in the ledger key.
const KEY_SEPARATOR: &str = ":";

/// The ledger key a caller's operation id becomes on one fleet.
pub(super) fn scoped_key(fleet: &str, operation: &str) -> String {
    [fleet, operation].join(KEY_SEPARATOR)
}

/// The turn a steer asks for: the same fields on the first send and on
/// every repeat, which is what makes the digest comparison mean anything.
pub(super) const fn steer_turn<'a>(
    fleet: &'a Uuid7,
    workspace: &'a Uuid7,
    actor: &'a str,
    request_json: &'a str,
    key: Option<&'a str>,
) -> IncomingTurn<'a> {
    IncomingTurn {
        producer: Producer::Steer,
        // Mapped explicitly, never by `unwrap_or`-ing into a default: `Key`'s
        // own note warns that an `Option` lets a caller which HAS an identity
        // lose deduplication by omission, and this is the call site that would
        // do it.
        key: match key {
            Some(repeated) => Key::Repeated(repeated),
            None => Key::Unrepeatable,
        },
        fleet,
        workspace,
        actor,
        event_type: TurnKind::Chat,
        request_json,
        // A steer is read on the event tail that carried it, never posted to a thread.
        reply: Reply::None,
        sender_id: None,
    }
}

/// The turn a fleet's steer asks for: a person's steer in every field but
/// its actor, its body and its reply, and the same on every repeat.
///
/// The reply is the sender event's own destination, copied inside the
/// turn statement, so the target answers in the thread the sender was
/// asked from.
pub(super) const fn fleet_steer_turn<'a>(
    fleet: &'a Uuid7,
    workspace: &'a Uuid7,
    actor: &'a str,
    request_json: &'a str,
    key: &'a str,
    sender_fleet: &'a Uuid7,
    sender_event: &'a Uuid7,
) -> IncomingTurn<'a> {
    IncomingTurn {
        producer: Producer::Steer,
        key: Key::Repeated(key),
        fleet,
        workspace,
        actor,
        event_type: TurnKind::Chat,
        request_json,
        reply: Reply::Inherit {
            turn_id: sender_event,
        },
        sender_id: Some(sender_fleet),
    }
}
