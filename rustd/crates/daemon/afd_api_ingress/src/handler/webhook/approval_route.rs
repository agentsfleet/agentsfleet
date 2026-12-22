//! `POST /v1/webhooks/{fleet_id}/approval` — an approver's answer, arriving.
//!
//! A person pressed approve or deny on a Slack message and Slack posted the
//! interactive payload here; this resolves the gate the fleet is parked on.
//!
//! # This route writes a ROW where every other one in this family writes a stream entry
//!
//! The rest of the signed-ingress family appends an event and lets a runner
//! decide what it means. An approval is already a decision — there is nothing
//! for a fleet to reason over — so it goes straight to the approvals service,
//! which is the same door the dashboard and the sweeper use. One door is what
//! makes the decision atomic across all three: a dashboard click racing this
//! callback sees the gate already resolved rather than writing a second answer.
//!
//! # The fleet in the URL is a FILTER, not a lookup
//!
//! The fleet id is bound into the resolving statement's `WHERE`, so a payload
//! naming a gate that belongs to another fleet resolves nothing rather than
//! resolving someone else's gate. That binding is the reason the path carries
//! a fleet id at all for a body that already names its own action.

use std::sync::Arc;

use af_core::error_code;
use afd_approval::{Decision, Resolution};
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use axum::{Json, body::Bytes};
use http::{HeaderMap, StatusCode};
use serde::Deserialize;

use crate::handler::{Refusal, webhook};
use crate::services::{IngressPlane, MentionIngress as _, WorkspaceApprovals as _};
use afd_http::handler::{FleetPath, parse_fleet_id};

use super::verify_platform::verified_approval;
/// What a resolved gate is answered with. Deliberately not
/// `afd_api_wire::approval::ResolvedResponse` — that is the dashboard's shape, and a
/// callback sender is owed a different one.
use afd_api_wire::ingress::Resolved;

/// The scoped event a failed resolution is logged under.
const EVENT_RESOLVE: &str = "approval_webhook_resolve_failed";

/// What an approver's answer is recorded as having come from.
///
/// The audit column is read by operators and by the dashboard, and a value
/// that changed would split one gate's history across two spellings.
const BY_SLACK_WEBHOOK: &str = "slack:webhook";

/// The answer meaning the gate may proceed.
const DECISION_APPROVE: &str = "approve";

/// The answer meaning it may not.
const DECISION_DENY: &str = "deny";

/// What a resolved gate is answered with.
const STATUS_RESOLVED: &str = "resolved";

/// The refusal a body this route cannot read as an answer earns.
const DETAIL_INVALID_BODY: &str =
    "Approval payload could not be parsed. Expected an action and a decision.";

/// The refusal a body naming an answer that is not one earns.
const DETAIL_INVALID_DECISION: &str = "The decision must be approve or deny.";

/// The refusal an answer to an archived fleet's approval earns.
const DETAIL_FLEET_ARCHIVED: &str = "The fleet is archived, so its approvals take no answer.";

/// The refusal a payload naming no gate of this fleet's earns.
const DETAIL_NOT_FOUND: &str = "No pending approval matches this action for this fleet.";

/// The refusal an unlinked Slack user clicking Approve earns.
const DETAIL_UNLINKED_APPROVER: &str =
    "Slack user is not linked to a workspace member authorized to resolve approvals.";

#[derive(Debug, Deserialize)]
struct SlackEntityRef {
    id: String,
}

/// The payload Slack posts, reduced to the fields this route reads.
///
/// Unknown fields are ignored rather than refused. The payload must name the
/// Slack team and user who pressed the button, and that pair must match
/// `connector.person_links` before the gate is resolved.
#[derive(Debug, Deserialize)]
struct Answer {
    /// The gate this answers.
    action_id: String,
    /// `approve` or `deny`, and nothing else.
    decision: String,
    #[serde(default)]
    team_id: Option<String>,
    #[serde(default)]
    user_id: Option<String>,
    #[serde(default)]
    team: Option<SlackEntityRef>,
    #[serde(default)]
    user: Option<SlackEntityRef>,
}

impl Answer {
    /// The Slack team and user who pressed the button, when the payload names both.
    fn slack_identity(&self) -> Option<(&str, &str)> {
        let team = self
            .team_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.team
                    .as_ref()
                    .map(|t| t.id.as_str())
                    .filter(|s| !s.is_empty())
            })?;
        let user = self
            .user_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.user
                    .as_ref()
                    .map(|u| u.id.as_str())
                    .filter(|s| !s.is_empty())
            })?;
        Some((team, user))
    }
}

/// `POST /v1/webhooks/{fleet_id}/approval`.
///
/// # Errors
/// The wall's refusals, `UZ-WH-002` for a body this route cannot read as an
/// answer, `UZ-AUTH-001` when the Slack team or user is missing or not linked
/// to a workspace member, and `UZ-APPROVAL-002` for a payload naming no gate of
/// this fleet's.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/webhooks/{fleet_id}/approval",
    tag = afd_http::openapi::tag::WEBHOOKS,
    operation_id = "approval_webhook",
    summary = "Resolve a fleet approval gate",
    description = concat!(
        "Approves or rejects a fleet's pending request from a Slack interactive action. ",
        "The body requires a valid signature using the deployment's approval signing secret ",
        "and must name a Slack team and user linked to a workspace member.",
    ),
    request_body(content = serde_json::Value, description = afd_http::openapi::DELIVERY),
    params(
        afd_http::openapi::path::FleetOnly,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = Resolved<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 401, description = afd_http::openapi::UNVERIFIED),
        (status = 403, description = afd_http::openapi::FORBIDDEN),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn receive<D: IngressPlane>(
    State(services): State<Arc<D>>,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;

    // Nothing above this line has read the body as anything but bytes.
    let proven = verified_approval(&services, &headers, body).await?;

    let answer: Answer = serde_json::from_slice(&proven.body).map_err(|_unreadable| {
        Refusal::coded(error_code::WEBHOOK_MALFORMED, DETAIL_INVALID_BODY)
    })?;

    if answer.action_id.is_empty() {
        return Err(Refusal::coded(
            error_code::WEBHOOK_MALFORMED,
            DETAIL_INVALID_BODY,
        ));
    }

    let outcome = match answer.decision.as_str() {
        DECISION_APPROVE => Decision::Approved,
        DECISION_DENY => Decision::Denied,
        // A question's answer is the dashboard's: a chat button carries no
        // answer text.
        _unknown => {
            return Err(Refusal::coded(
                error_code::WEBHOOK_MALFORMED,
                DETAIL_INVALID_DECISION,
            ));
        }
    };

    // A payload that does not say who pressed the button answers for nobody.
    let Some((team_id, user_id)) = answer.slack_identity() else {
        return Err(Refusal::coded(
            error_code::AUTH_FORBIDDEN,
            DETAIL_UNLINKED_APPROVER,
        ));
    };
    let Some(workspace) = services
        .ingress()
        .fleet_workspace(&fleet)
        .await
        .map_err(Refusal::at(EVENT_RESOLVE))?
    else {
        return Err(Refusal::coded(
            error_code::APPROVAL_NOT_FOUND,
            DETAIL_NOT_FOUND,
        ));
    };
    let allowed = services
        .ingress()
        .slack_person_allowed(&workspace, team_id, user_id)
        .await
        .map_err(Refusal::at(EVENT_RESOLVE))?;
    if !allowed {
        return Err(Refusal::coded(
            error_code::AUTH_FORBIDDEN,
            DETAIL_UNLINKED_APPROVER,
        ));
    }

    let resolution = services
        .approvals()
        .resolve(
            &answer.action_id,
            outcome,
            BY_SLACK_WEBHOOK,
            webhook::REASON_APPROVAL_WEBHOOK,
            Some(fleet.as_str()),
        )
        .await
        .map_err(Refusal::at(EVENT_RESOLVE))?;

    // A gate somebody already answered is answered 200 rather than 409 here,
    // where the dashboard's own route answers 409. Slack retries a non-2xx and
    // retrying cannot change an already-resolved gate, so a conflict status
    // would buy a retry storm and no new information. Both outcomes answer
    // `resolved`.
    match resolution {
        Resolution::Resolved(_) | Resolution::AlreadyResolved(_) => {}
        Resolution::FleetArchived => {
            return Err(Refusal::coded(
                error_code::AGENTSFLEET_ARCHIVED,
                DETAIL_FLEET_ARCHIVED,
            ));
        }
        Resolution::NotFound => {
            return Err(Refusal::coded(
                error_code::APPROVAL_NOT_FOUND,
                DETAIL_NOT_FOUND,
            ));
        }
    }

    Ok((
        StatusCode::OK,
        Json(Resolved {
            status: STATUS_RESOLVED.into(),
            action_id: answer.action_id.as_str().into(),
            decision: answer.decision.as_str().into(),
        }),
    )
        .into_response())
}
