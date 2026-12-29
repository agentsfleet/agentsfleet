//! Owing a delivery from inside the report's transaction.
//!
//! The table itself lives in [`afd_outbound::delivery`], which owns every
//! statement that touches `loops.done_app_turns`. This module is the seam: it
//! mints the row's identifier from this store's entropy, calls the owner's verb
//! on the transaction's own connection, and hands the new row's identifier back
//! so the post-commit path can ring the outbound workers' wake.
//!
//! Not `super::deliver`, which is the inbound half — what an assignment the gates
//! admit becomes when a runner takes it. This is the outbound one: the record that an
//! answer exists and has not reached anybody yet.
//!
//! # Why the statements are NOT here
//!
//! They were, briefly, and the split immediately produced two `UPDATE … SET
//! receipt` statements differing by one guard and two structs for the same six
//! columns — one on each side of the crate boundary. `afd_turns::view::sql` carries
//! the same lesson in its own note. The owner is the crate that DELIVERS; this
//! one commits the delivery and then gets out of the way.

use af_core::id::Uuid7;
use afd_app::Provider;
use afd_outbound::delivery::{self, Delivery};
use jiff::Timestamp;
use sqlx::PgConnection;

use crate::error::{Result, query};
use crate::run::store::Runs;

/// Statement name, for the context a destination read failure carries.
const CONTEXT_REPLY: &str = "read reply destination";

/// Logged when a stored app id names no app.
const EVENT_REPLY_PROVIDER_UNKNOWN: &str = "report_reply_provider_unknown";

/// Logged when the bus refuses the outbound workers' wake.
pub(crate) const EVENT_OUTBOUND_WAKE_LOST: &str = "outbound_wake_lost";

/// Where a settled event's answer goes, as its producer recorded it.
///
/// Parsed once, here, so everything downstream holds the app TYPE: the
/// report also holds the run's model provider as a string, and nothing past
/// this point can confuse the two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyDestination {
    /// The app whose poster delivers the answer.
    pub provider: Provider,
    /// The address only that poster reads.
    pub address: String,
}

/// An answer this report newly owed.
///
/// Carried out of the transaction to the wake that follows the commit. The
/// wake names only the row: a worker claims it and reads where it is owed
/// from what was committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owing {
    /// The delivery row this report wrote.
    pub delivery: Uuid7,
}

/// Parses one stored `(reply_provider, reply_address)` pair, logging once if
/// the recorded app id names no known provider.
pub(crate) fn parse_reply_destination(
    fleet_id: &Uuid7,
    turn_id: &Uuid7,
    app: &str,
    address: String,
) -> Option<ReplyDestination> {
    let parsed = Provider::parse(app).map(|provider| ReplyDestination { provider, address });
    if parsed.is_none() {
        let (fleet_id, agentsfleet_turn_id, event, message) = (
            fleet_id.as_str(),
            turn_id.as_str(),
            EVENT_REPLY_PROVIDER_UNKNOWN,
            format_args!("the recorded app names no app; the answer is owed nowhere"),
        );
        tracing::warn!(message, fleet_id, agentsfleet_turn_id, event);
    }
    parsed
}

impl Runs {
    /// The destination the settled event was admitted with, or `None`.
    ///
    /// Runs on the report's own transaction, through the ledger owner's
    /// statement, so the answer describes the same snapshot the settle does.
    /// `None` covers three cases that owe the same nothing: an event the
    /// ledger never admitted, an event admitted with no destination, and a stored
    /// app id no app answers to — the last logged, because only an
    /// out-of-band edit or a removed app writes one.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub(crate) async fn reply_destination(
        connection: &mut PgConnection,
        fleet_id: &Uuid7,
        turn_id: &Uuid7,
    ) -> Result<Option<ReplyDestination>> {
        let stored: Option<(String, String)> =
            sqlx::query_as(afd_turns::sql::SELECT_REPLY_DESTINATION)
                .bind(fleet_id)
                .bind(turn_id)
                .fetch_optional(&mut *connection)
                .await
                .map_err(query(CONTEXT_REPLY))?;
        Ok(stored
            .and_then(|(app, address)| parse_reply_destination(fleet_id, turn_id, &app, address)))
    }

    /// Record that this answer is owed to its destination.
    ///
    /// Runs on the caller's connection, inside the report's transaction, so the
    /// delivery and the result it describes share one fate. A rollback that
    /// un-does the settle un-does this too, which is the property that makes
    /// "committed and charged" and "a delivery is owed" the same instant.
    ///
    /// Answers the row this call created, or `None` when nothing is newly owed
    /// — an empty answer, or a repeat that conflicted. The caller wakes the
    /// outbound workers only for what it actually wrote, so a replayed report
    /// cannot ring for an answer already in flight.
    ///
    /// # Errors
    /// Reports an entropy source that could not produce the row's identifier,
    /// an instant that cannot be encoded, and a datastore that would not answer.
    pub async fn owe_delivery(
        &self,
        connection: &mut PgConnection,
        delivery: Delivery<'_>,
        now: Timestamp,
    ) -> Result<Option<Uuid7>> {
        let row_id = self.entropy().uuid7(now)?;
        // The report's own token, so no holder's write matches it until a
        // claim replaces it.
        let token = self.entropy().uuid7(now)?;
        let written = delivery::owe(connection, &row_id, &token, delivery).await?;
        Ok(written.then_some(row_id))
    }

    /// Ping the outbound workers that an owed answer committed.
    ///
    /// At most once: a lost ping costs the answer up to one claim pass of
    /// latency and never the answer, because the row is free to claim the
    /// moment its report committed. So a refusal is logged here, once, and
    /// never returned: no caller could do more with it.
    pub async fn wake_delivery(&self, owed: &Uuid7) {
        if let Err(error) = self
            .streams()
            .publish(&afd_bus::Subject::DeliveryWake, owed.as_str())
            .await
        {
            let error_code = error.code().as_str();
            let reason = error.reason();
            {
                let (event, message) = (
                    &EVENT_OUTBOUND_WAKE_LOST,
                    format_args!("the answer waits for the next claim pass"),
                );
                tracing::warn!(message, event, error_code, reason);
            };
        }
    }
}

#[cfg(all(test, feature = "test-util"))]
#[path = "delivery_tests.rs"]
mod tests;
