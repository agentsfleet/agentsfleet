//! The runner's access verb: a fleet asking a person to restore access to a
//! workspace app, secret, or MCP server that was explicitly restricted on it.
//!
//! Workspace apps and host-bound secrets are inherited by default. A run only
//! calls this verb when access was explicitly restricted on the fleet; the
//! daemon raises a human restore card and the run waits for Approve or Deny.

use std::borrow::Cow;

use af_validate::nul_free;
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::tool_detail::{CALL_NUMBER_MAX, CALL_NUMBER_MIN};

/// The recorded result of the call that pauses for a person's decision.
#[must_use]
pub fn waiting_for_access(name: &str) -> String {
    format!("Waiting for a person to approve access to {name}.")
}

/// `POST /v1/runners/me/runs/{run_id}/access` request.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct AccessRequest<'a> {
    /// The run's fencing token; a holder the fleet has superseded is refused.
    #[garde(skip)]
    pub fencing_token: u64,
    /// The tool call's number within the fenced run, when supplied by the runner.
    #[cfg_attr(
        feature = "openapi",
        schema(minimum = 1, maximum = 9_223_372_036_854_775_807_u64)
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(range(min = CALL_NUMBER_MIN, max = CALL_NUMBER_MAX)))]
    pub call_number: Option<u64>,
    /// The workspace app, secret, or MCP server name, such as `github` or `sentry`.
    // limit: DM12
    #[serde(borrow)]
    #[garde(length(bytes, min = 1, max = 128), custom(nul_free))]
    pub name: Cow<'a, str>,
}

/// What happened when the fleet asked for a workspace resource.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessOutcome {
    /// This turn raised a new restore card and waits on a person.
    Raised,
    /// Another turn already raised an open restore card for this restriction.
    Pending,
    /// The fleet is not restricted from this resource; workspace access covers it.
    Covered,
}

/// What an access request did.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessRequested<'a> {
    /// What took place independent of whether the transaction saw the card ID.
    pub state: AccessOutcome,
    /// The active restriction row id when restricted, or `null` when covered.
    #[serde(borrow)]
    pub restriction_id: Option<Cow<'a, str>>,
    /// The card when observed. A concurrent pending request may not yet see its ID.
    /// Runners use `state` to decide whether this turn waits or continues.
    #[serde(borrow)]
    pub gate_id: Option<Cow<'a, str>>,
}

#[cfg(test)]
mod tests;
