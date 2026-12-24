//! The narrative log over HTTP: a workspace's history, a fleet's, and one
//! event expanded (`TurnSummary` for lists, `TurnDetail` with bodies and
//! uploads for thread and single-turn reads). 404 hides cross-workspace and
//! cross-fleet lookups identically.

pub(crate) mod download;
mod query;
pub(crate) mod stop;
pub(crate) mod tool_call;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::turn::{TurnDetail, TurnUpload, TurnsResponse, uploads_of};
use afd_turns::view::{Cursor, TurnDetailRow, TurnRow, next_cursor};
use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};
use const_format::concatcp;
use serde::Deserialize;

use afd_http::handler::{FleetPath, parse_id};

use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceTurns as _};

use self::query::{Listing, WorkspaceListing};

/// The scoped events each verb's failures are logged under.
const EVENT_WORKSPACE_LIST: &str = "workspace_turns_list_failed";
const EVENT_FLEET_LIST: &str = "fleet_turns_list_failed";
const EVENT_DETAIL: &str = "fleet_turn_detail_failed";

/// The refusal a fleet segment that is not an identifier earns.
const DETAIL_FLEET_ID: &str = "fleet_id must be a UUIDv7";

/// The refusal an event segment this daemon will not look up earns.
///
/// Names the bound rather than presence: an over-long identifier was sent,
/// and telling its sender it is missing sends them looking for the wrong fix.
const DETAIL_TURN_ID: &str = concatcp!("turn_id must be 1-", TURN_ID_MAX_LEN, " bytes");

/// The refusal an event this workspace and fleet do not hold earns.
///
/// `S_EVENT_NOT_FOUND`, kept verbatim.
const DETAIL_TURN_NOT_FOUND: &str = "Turn not found";

/// The longest event identifier this surface will look up.
///
/// `TURN_ID_MAX_LEN`, mirrored. `turn_id` is the producer's key on `thread.turns` and
/// arrives on the wire from the producer rather than being minted here, so
/// there is no shape to validate. This bound only refuses an identifier long
/// enough to be an attack on the index rather than a lookup.
const TURN_ID_MAX_LEN: usize = 256;

/// The segments the expanded read's template carries.
#[derive(Debug, Deserialize, garde::Validate)]
pub(crate) struct TurnPath {
    /// The fleet named in the path, still text.
    // Parsed rather than bounded: an identifier has one length.
    #[garde(skip)]
    pub fleet_id: String,
    /// The event named in the path. Free-form TEXT, never an identifier this
    /// daemon minted.
    #[garde(length(bytes, min = 1, max = TURN_ID_MAX_LEN))]
    pub turn_id: String,
}

/// `GET /v1/workspaces/{workspace_id}/turns` — the whole workspace's history.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/turns",
    tag = afd_http::openapi::tag::WORKSPACES,
    operation_id = "list_workspace_turns",
    summary = "List workspace turn history",
    description = concat!(
        "Lists workspace turns newest first. Filter by `fleet_id`, `actor` pattern, or ",
        "`since` time. `since` accepts a duration or RFC 3339 timestamp and cannot be ",
        "combined with `cursor`.",
    ),
    params(
        afd_http::openapi::path::Workspace,
        ("fleet_id" = Option<String>, Query, description = "Drill down to one fleet within the workspace."),
        afd_http::openapi::query::TurnFilter,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = TurnsResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn workspace_list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let asked = WorkspaceListing::parse(&query.unwrap_or_default(), services.pages().list)?;
    let page = services
        .events()
        .page_for_workspace(
            &owned.workspace,
            asked.fleet.as_ref(),
            &asked.listing.filter,
            asked.listing.cursor.as_ref(),
            asked.listing.limit,
        )
        .await
        .map_err(Refusal::at(EVENT_WORKSPACE_LIST))?;

    Ok(Json(page_response(&page, asked.listing.limit)).into_response())
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns` — one fleet's.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "list_fleet_turns",
    extensions(("x-mcp-tool" = json!(true))),
    summary = "List a fleet's turn history",
    description = concat!(
        "Returns fleet turns with the newest turn first. Filter with ",
        "`actor` or `since`. You cannot use `since` and `cursor` together. ",
    ),
    params(
        afd_http::openapi::path::Fleet,
        afd_http::openapi::query::TurnFilter,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = TurnsResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn fleet_list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet(&fleet_id)?;
    let asked = Listing::parse(&query.unwrap_or_default(), services.pages().list)?;
    let page = services
        .events()
        .page_for_workspace(
            &owned.workspace,
            Some(&fleet),
            &asked.filter,
            asked.cursor.as_ref(),
            asked.limit,
        )
        .await
        .map_err(Refusal::at(EVENT_FLEET_LIST))?;

    Ok(Json(page_response(&page, asked.limit)).into_response())
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "get_fleet_turn",
    extensions(("x-mcp-tool" = json!(true))),
    summary = "Read one fleet turn",
    description = concat!(
        "Returns one turn's request body and full reply. Turn lists omit these bodies; ",
        "fetch details when opening a turn. Missing turns and turns outside your ",
        "workspace both return 404.",
    ),
    params(
        afd_http::openapi::path::Turn,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = TurnDetail<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn detail<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(path): Path<TurnPath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet(&path.fleet_id)?;
    let path = bounded_path(path)?;

    let found = services
        .events()
        .one(
            &owned.workspace,
            &fleet,
            // An id that is not a UUIDv7 names no event: the same 404.
            &Uuid7::parse(&path.turn_id).map_err(|_text| {
                Refusal::coded(error_code::TURN_NOT_FOUND, DETAIL_TURN_NOT_FOUND)
            })?,
        )
        .await
        .map_err(Refusal::at(EVENT_DETAIL))?;

    let event =
        found.ok_or_else(|| Refusal::coded(error_code::TURN_NOT_FOUND, DETAIL_TURN_NOT_FOUND))?;
    let uploads = load_uploads_for_turns(
        services.as_ref(),
        &owned.workspace,
        &fleet,
        std::slice::from_ref(&event),
        EVENT_DETAIL,
    )
    .await?;
    Ok(Json(expanded_with_uploads(&event, &uploads)).into_response())
}

/// A path whose `turn_id` its bound has proved, or the refusal naming it.
///
/// The bound is the only one either event path declares, so any report is
/// that one; the store is never asked for an identifier it could not hold.
fn bounded_path<P: garde::Validate<Context = ()>>(path: P) -> Result<garde::Valid<P>, Refusal> {
    garde::Unvalidated::new(path)
        .validate()
        .map_err(|_report| Refusal::malformed(DETAIL_TURN_ID))
}

/// The fleet the path names, or the refusal a non-identifier earns.
///
/// This surface's own sentence, which predates the shared one and is already
/// on the wire.
fn parse_fleet(fleet_id: &str) -> Result<Uuid7, Refusal> {
    parse_id(fleet_id, DETAIL_FLEET_ID)
}

/// One page, with the cursor the next one resumes from.
fn page_response(page: &[TurnRow], limit: i64) -> TurnsResponse<'_> {
    TurnsResponse {
        items: page.iter().map(TurnRow::summary).collect(),
        next_cursor: next_cursor(page, limit)
            .as_ref()
            .map(Cursor::encode)
            .map(Cow::Owned),
    }
}

#[derive(Default)]
pub(crate) struct TurnFiles {
    pub(super) uploads: BTreeMap<Uuid7, TurnUpload>,
    pub(super) artifacts: BTreeMap<Uuid7, Vec<af_wire::artifact::Artifact>>,
}

/// Batch-loads stored upload metadata referenced by `rows` in one fleet-scoped query.
pub(crate) async fn load_uploads_for_turns<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    fleet: &Uuid7,
    rows: &[TurnDetailRow],
    event: &'static str,
) -> Result<TurnFiles, Refusal> {
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for row in rows {
        for raw in uploads_of(&row.request_json) {
            if let Ok(id) = Uuid7::parse(&raw)
                && seen.insert(id.clone())
            {
                ids.push(id);
            }
        }
    }
    let turns: Vec<_> = rows
        .iter()
        .filter(|r| {
            r.response_text
                .as_deref()
                .is_some_and(|text| text.contains("/workspace/"))
        })
        .map(|r| r.row.turn_id.clone())
        .collect();
    let files = services.uploads();
    let (stored, artifacts) = tokio::try_join!(
        files.list_by_ids(workspace, fleet, &ids),
        files.artifacts(workspace, fleet, &turns)
    )
    .map_err(Refusal::at(event))?;
    let uploads = stored
        .into_iter()
        .map(|u| {
            let key = u.id.clone();
            let item = TurnUpload {
                id: u.id.to_string(),
                name: u.name,
                media_type: u.media_type,
                size_bytes: u.size_bytes,
            };
            (key, item)
        })
        .collect();
    Ok(TurnFiles { uploads, artifacts })
}

/// One stored row, as the expanded read shows it, without resolved uploads.
#[cfg(test)]
pub(crate) fn expanded(event: &TurnDetailRow) -> TurnDetail<'_> {
    expanded_with_uploads(event, &TurnFiles::default())
}

/// One stored row, as the expanded read shows it, carrying resolved upload metadata.
pub(crate) fn expanded_with_uploads<'a>(
    event: &'a TurnDetailRow,
    files: &TurnFiles,
) -> TurnDetail<'a> {
    let row = &event.row;
    let turn_uploads = uploads_of(&event.request_json)
        .into_iter()
        .filter_map(|raw| Uuid7::parse(&raw).ok())
        .filter_map(|id| files.uploads.get(&id).cloned())
        .collect();
    TurnDetail {
        fleet_id: Cow::Borrowed(row.fleet_id.as_str()),
        turn_id: Cow::Borrowed(row.turn_id.as_str()),
        workspace_id: Cow::Borrowed(row.workspace_id.as_str()),
        actor: Cow::Borrowed(&row.actor),
        event_type: Cow::Borrowed(&row.event_type),
        status: Cow::Borrowed(&row.status),
        request_json: Cow::Borrowed(&event.request_json),
        response_text: event.response_text.as_deref().map(Cow::Borrowed),
        // The column is JSONB, so its text is always JSON; `ok()` is the
        // parser's signature, not a reachable drop.
        tool_calls: event
            .tool_calls
            .as_deref()
            .and_then(|stored| serde_json::from_str(stored).ok()),
        durable_task_activity: event.durable_task_activity.clone(),
        tokens: row.tokens,
        wall_ms: row.wall_ms,
        failure_label: row.failure_label.as_deref().map(Cow::Borrowed),
        failure_detail: row.failure_detail.as_deref().map(Cow::Borrowed),
        resumes_turn_id: row
            .resumes_turn_id
            .as_ref()
            .map(|id| Cow::Borrowed(id.as_str())),
        continued_by_turn_id: event
            .continued_by_turn_id
            .as_ref()
            .map(|id| Cow::Borrowed(id.as_str())),
        created_at: row.created_at,
        updated_at: row.updated_at,
        cost_nanos: row.cost_nanos,
        durable_task_id: row
            .durable_task_id
            .as_ref()
            .map(|id| Cow::Borrowed(id.as_str())),
        durable_task_title: row.durable_task_title.as_deref().map(Cow::Borrowed),
        uploads: turn_uploads,
        artifacts: files
            .artifacts
            .get(&row.turn_id)
            .cloned()
            .unwrap_or_default(),
    }
}
