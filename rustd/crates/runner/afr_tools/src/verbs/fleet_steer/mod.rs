//! `fleet_steer`: work this fleet puts on another fleet in its workspace.
//!
//! The text is masked for every token the run minted before it leaves, and
//! `agentsfleetd` masks the fleet's stored secrets. The tool answers at once:
//! the other fleet runs on its own, under its own access, and can answer with
//! this same tool. Its progress is read with `fleet_activity`.

use af_core::id::Uuid7;
use af_wire::steer_verb::{FleetSteerAccepted, FleetSteerIntent};
use schemars::JsonSchema;
use serde::Deserialize;

use super::answered_with;
use crate::catalog::{Entry, FLEET_STEER};
use crate::egress;
use crate::handler::Handler;
use crate::runtime::{ToolContext, ToolErrorCode};
use guffbolt::ToolOutput;

/// What a fleet id that is not one reads back.
pub(super) const DETAIL_FLEET_ID: &str = "fleet_id must be a fleet's id, as fleet_activity lists it or a message from that fleet names it";

/// `fleet_steer`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Steer {
    /// The fleet to ask: its `fleet_id` from `fleet_activity`, or from the
    /// first line of a message another fleet sent this one.
    fleet_id: String,
    /// Why the recipient needs this message.
    intent: FleetSteerIntent,
    /// What changed or what you need. At most 1,048,576 characters.
    text: String,
}

/// Asks another fleet in this workspace to do something.
#[derive(Debug)]
pub(crate) struct FleetSteer;

#[async_trait::async_trait]
impl Handler for FleetSteer {
    const ENTRY: &'static Entry = &FLEET_STEER;
    const DESCRIPTION: &'static str = "Send work, questions, results or blockers to another \
        fleet by fleet_id. Follow up whenever there is new work or information. Name the \
        changed step or result when repeating work. The delivery receipt is enough. Never \
        call just to acknowledge. Silence is fine. Read progress with fleet_activity.";
    type Arguments = Steer;

    async fn run(&self, arguments: Steer, context: ToolContext<'_, '_>) -> ToolOutput {
        let Ok(fleet) = Uuid7::parse(&arguments.fleet_id) else {
            return ToolOutput::failed(ToolErrorCode::InvalidArguments, DETAIL_FLEET_ID);
        };
        let text = egress::masked(context.run, arguments.text);
        answered_with(
            context
                .run
                .verbs
                .fleet_steer(&fleet, arguments.intent, &text)
                .await,
            |accepted| ToolOutput::succeeded(sentence(&fleet, &accepted)),
        )
    }
}

/// Quiet receipts end the exchange without inviting a retry.
fn sentence(fleet: &Uuid7, accepted: &FleetSteerAccepted<'_>) -> String {
    match accepted {
        FleetSteerAccepted::Admitted { turn_id, replayed: false } => format!(
            "Delivered to fleet {fleet} as event {turn_id}. It runs on its own."
        ),
        FleetSteerAccepted::Admitted { turn_id, replayed: true } => format!(
            "Fleet {fleet} already has event {turn_id}. This is the same run."
        ),
        FleetSteerAccepted::Acknowledged =>
            "Acknowledgment only. No message sent or run started. No reply needed.".to_owned(),
        FleetSteerAccepted::Unchanged =>
            "No new information. No message sent or run started. Follow up only when something changes.".to_owned(),
    }
}

#[cfg(test)]
mod tests;
