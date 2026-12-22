//! `request_access`: the fleet asks a person to approve one secret or
//! integration of its workspace, by name.
//!
//! ```text
//!  request_access {name, scope?}
//!    the run holds it, no scope ─► answered here; no request, no card
//!    otherwise                  ─► POST L/access
//!    201, a card for this turn ─► the run ends waiting; Approve or Deny resumes it
//!    200, already approved     ─► the run goes on holding it
//!    200, an earlier card      ─► the run goes on without it
//!    refused                   ─► "[kind] sentence"; the run goes on
//! ```
//!
//! The run ends the way `ask_user` ends it: the call asks, the step's other
//! calls run, and the person's answer on the card becomes this call's result.
//! `agentsfleetd` decides every refusal — the vault, the connected
//! integrations, a GitHub scope, a secret's host — and raises the card
//! itself, so the report raises no question for it. The bounds the wire
//! declares are proved here first, so a request no daemon would read never
//! leaves the runner.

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
    /// The secret's key in the workspace vault, such as `sentry`, or a
    /// connected integration, such as `github`.
    name: String,
    /// For `github` only: `{"repositories": ["owner/name"], "access": "read"}`
    /// or `{"repositories": ["owner/name"], "access": "write"}` (with optional
    /// `"base"` or `"bases": {"owner/name": "branch"}`).
    scope: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Asks for one secret or integration for this fleet.
#[derive(Debug)]
pub(crate) struct RequestAccess;

#[async_trait::async_trait]
impl Handler for RequestAccess {
    const GUIDANCE: &'static str = "Use request_access when the person's newest request needs a secret or \
        connected app this fleet lacks. Hosts listed under `Signed in to:` in Workspace integrations \
        are already authenticated automatically and need no request. Ask for one credential name. \
        For GitHub include the repositories and read or write access. Connected apps and saved secrets \
        approve automatically unless a person revoked them, in which case a person approves on a card.";
    const ENTRY: &'static Entry = &REQUEST_ACCESS;
    const DESCRIPTION: &'static str = "Call this tool only when the person's newest message \
        asks for work that needs access to a secret or connected app not already listed under \
        `Signed in to:`. Do not call it for a question, a greeting, an already signed-in host, or \
        an approval; answer those in plain text. Ask for one name in the workspace, such as a \
        revoked secret or `github` with its scope. Saved secrets and connected apps approve \
        automatically; a grant a person revoked pauses for a person to approve on a card.";
    type Arguments = Request;

    async fn run(&self, arguments: Request, context: ToolContext<'_, '_>) -> ToolOutput {
        let name = arguments.name;
        // A workspace's secrets and scopeless connections ride every run's
        // policy, so asking for one this run holds would only end the turn.
        if arguments.scope.is_none() && context.run.egress.lock().await.holds(&name) {
            return ToolOutput::succeeded(held(&name));
        }
        // The run's fence is the supervisor's to add: a tool never holds it.
        let request = AccessRequest {
            fencing_token: 0,
            call_number: context.run.calls.of(&context.call_ref.call_id),
            name: Cow::Borrowed(&name),
            scope: arguments.scope,
        };
        if let Err(report) = request.validate() {
            return ToolOutput::failed(ToolErrorCode::InvalidArguments, &report.to_string());
        }
        answered_with(
            context.run.verbs.access(request).await,
            |answer| match answer {
                AccessAnswer::Asked => ToolOutput::asks(waiting_for_access(&name)),
                // Connection-approved: end waiting silently (empty response_text suppresses
                // Slack/outbound noise) so the immediately admitted answer turn starts with
                // the newly approved binding and checkout.
                AccessAnswer::Approved => ToolOutput::asks(String::new()),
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
    format!("{name} is already approved for this fleet, and this run holds it.")
}

#[cfg(test)]
mod tests;
