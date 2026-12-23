//! `request_access`: the fleet asks a person to restore access to one
//! restricted secret, connected app, or MCP server of its workspace, by name.
//!
//! ```text
//!  request_access {name}
//!    the run holds it          ─► answered here; no request, no card
//!    otherwise                 ─► POST L/access
//!    201, a card for this turn ─► the run ends waiting; Approve or Deny resumes it
//!    200, already available    ─► the run goes on holding it
//!    200, an earlier card      ─► the run goes on without it
//!    refused                   ─► "[kind] sentence"; the run goes on
//! ```
//!
//! The run ends the way `ask_user` ends it: the call asks, the step's other
//! calls run, and the person's answer on the card becomes this call's result.
//! `agentsfleetd` decides every refusal — the vault, connected apps, MCP
//! servers, and fleet access restrictions — and raises the card itself, so the
//! report raises no question for it. The bounds the wire declares are proved
//! here first, so a request no daemon would read never leaves the runner.

use std::borrow::Cow;

use af_wire::access_verb::{AccessRequest, waiting_for_access};
use garde::Validate as _;
use guffbolt::ToolOutput;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{AccessAnswer, answered_with};
use crate::catalog::{Entry, REQUEST_ACCESS};
use crate::handler::Handler;
use crate::runtime::{ToolContext, ToolErrorCode};

/// `request_access`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    /// The name of a restricted workspace secret, connected app (such as
    /// `github`), or MCP server slug.
    name: String,
}

/// Asks to restore one restricted secret, connected app, or MCP server for
/// this fleet.
#[derive(Debug)]
pub(crate) struct RequestAccess;

#[async_trait::async_trait]
impl Handler for RequestAccess {
    const GUIDANCE: &'static str = "Use request_access when the person's newest request needs a \
        workspace secret, connected app, or MCP server that is restricted on this fleet. Connected \
        apps, host-bound secrets, and MCP servers in the workspace are available by default and \
        listed under Workspace integrations (`Signed in to:` / `MCP servers:`); those need no \
        request. Ask for one restricted name and a person can restore access on a card.";
    const ENTRY: &'static Entry = &REQUEST_ACCESS;
    const DESCRIPTION: &'static str = "Call this tool only when the person's newest message \
        asks for work that needs a workspace secret, connected app, or MCP server currently \
        restricted on this fleet (not already listed under `Signed in to:` or `MCP servers:`). \
        Do not call it for a question, a greeting, an already available integration, or an \
        approval; answer those in plain text. Ask for one restricted name in the workspace to \
        pause for a person to restore access on a card.";
    type Arguments = Request;

    async fn run(&self, arguments: Request, context: ToolContext<'_, '_>) -> ToolOutput {
        let name = arguments.name;
        // The run's fence is the supervisor's to add: a tool never holds it.
        let request = AccessRequest {
            fencing_token: 0,
            call_number: context.run.calls.of(&context.call_ref.call_id),
            name: Cow::Borrowed(&name),
        };
        if let Err(report) = request.validate() {
            return ToolOutput::failed(ToolErrorCode::InvalidArguments, &report.to_string());
        }
        // Workspace-inherited secrets and connected apps ride every run's
        // policy, so asking for one this run already holds would only interrupt
        // the turn.
        if context.run.egress.lock().await.holds(&name) {
            return ToolOutput::succeeded(held(&name));
        }
        answered_with(
            context.run.verbs.access(request).await,
            |answer| match answer {
                AccessAnswer::Asked => ToolOutput::asks(waiting_for_access(&name)),
                AccessAnswer::Covered => ToolOutput::succeeded(held(&name)),
                AccessAnswer::Pending => ToolOutput::succeeded(format!(
                    "An earlier request for {name} still waits on a person's approval; this run \
                     does not hold it."
                )),
            },
        )
    }
}

/// What the model reads for a name its run already holds.
fn held(name: &str) -> String {
    format!("{name} is already available to this fleet, and this run holds it.")
}

#[cfg(test)]
mod tests;
