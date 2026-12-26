//! `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents` — read-only
//! listing of cross-turn asynchronous subagent lanes belonging to a fleet.

use std::borrow::Cow;
use std::sync::Arc;

use af_wire::subagent_verb::{SubagentListResponse, SubagentSummary};
use afd_fleet::subagent::SubagentRow;
use afd_http::handler::Refusal;
use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use http::header;

use crate::auth::WorkspaceContext;
use crate::handler::fleet::detail::{FleetPath, parse_fleet_id};
use crate::services::{TenantPlane, WorkspaceFleets as _};

const EVENT_READ: &str = "fleet_subagents_read_failed";

/// Lists subagent lanes belonging to one fleet in a workspace.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/subagents",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "list_fleet_subagents",
    summary = "List asynchronous subagent lanes for a fleet",
    description = concat!(
        "Returns cross-turn asynchronous subagent lanes belonging to the fleet, newest ",
        "first. Continue with `starting_after` and `limit`.",
    ),
    params(
        afd_http::openapi::path::Fleet,
        ("starting_after" = Option<String>, Query, description = "Use the previous response's `next_cursor` unchanged."),
        ("limit" = Option<u32>, Query, description = "Page size, 1 to 100. Defaults to 50."),
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = SubagentListResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let walk = afd_http::paging::walk(&query.unwrap_or_default(), services.pages().list)?;
    services
        .fleets()
        .ingress_status(&owned.workspace, &fleet)
        .await
        .map_err(Refusal::at(EVENT_READ))?
        .ok_or_else(crate::handler::fleet_not_found)?;
    let page = services
        .subagents()
        .list_fleet_subagents(&owned.workspace, &fleet, &walk)
        .await
        .map_err(Refusal::at(EVENT_READ))?;
    let next_cursor = page.next_cursor().map(Cow::Owned);
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(SubagentListResponse {
            items: page.rows.into_iter().map(summary_of).collect(),
            total: None,
            next_cursor,
        }),
    )
        .into_response())
}

fn summary_of(row: SubagentRow) -> SubagentSummary<'static> {
    SubagentSummary {
        conversation_id: Cow::Owned(row.conversation_id.into()),
        parent_lane_id: Cow::Owned(row.parent_lane_id.into()),
        role: Cow::Owned(row.role),
        workspace_mode: row.workspace_mode,
        status: Cow::Owned(row.status),
        model_override: row.model_override.map(Cow::Owned),
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}
