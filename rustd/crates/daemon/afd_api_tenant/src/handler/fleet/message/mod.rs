//! A fleet's message thread over HTTP: read the turns.
//!
//! The read pages history the event routes already serve; the write on the
//! same template — the only place in this daemon where a person puts work onto
//! a fleet's stream — is `message_steer.rs`.
//!
//! # The page is byte-budgeted, not byte-refused
//!
//! Every row here carries a trigger payload and an agent's full answer, so a
//! page of twenty-five can be enormous while a page of twenty-five listing
//! rows cannot. Rows join until the budget is spent and the cursor marks the
//! cut, which under keyset paging is a complete and truthful answer. The FIRST
//! row ships whatever it costs: a single oversized turn must not brick the
//! thread it sits at the top of.
//!
//! The write lives in `message_steer.rs`, split at the length cap.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_validate::Ceiling;
use af_validate::Limit;
use af_wire::turn::{ThreadResponse, TurnUpload};
use afd_turns::view::{Cursor, TurnDetailRow};
use axum::Json;
use axum::extract::{Path, Query, RawQuery, State, rejection::QueryRejection};
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;

use crate::auth::WorkspaceContext;
use crate::handler::turn::{expanded_with_uploads, load_uploads_for_turns};
use crate::handler::{Refusal, parameter};
use crate::services::{TenantPlane, WorkspaceTurns as _};

use super::detail::{FleetPath, parse_fleet_id};

/// The scoped event a failed thread read is logged under.
const EVENT_THREAD: &str = "fleet_thread_list_failed";

/// The `starting_after` parameter's name — this surface's cursor spelling.
const QUERY_STARTING_AFTER: &str = "starting_after";

/// The `limit` parameter's name.
const QUERY_LIMIT: &str = "limit";

const DETAIL_EVENT_TYPE: &str = "event_type must contain 1 to 64 bytes without null characters";

#[derive(Deserialize, garde::Validate)]
pub(crate) struct TurnFilter {
    #[garde(inner(length(bytes, min = 1, max = 64), custom(af_validate::nul_free)))]
    event_type: Option<String>,
}

fn event_type(asked: Result<Query<TurnFilter>, QueryRejection>) -> Result<Option<String>, Refusal> {
    let Query(asked) = asked.map_err(|_invalid| Refusal::malformed(DETAIL_EVENT_TYPE))?;
    let asked = garde::Unvalidated::new(asked)
        .validate()
        .map_err(|_invalid| Refusal::malformed(DETAIL_EVENT_TYPE))?;
    Ok(asked.event_type.clone())
}

/// The refusal a continuation this walk did not issue earns.
const DETAIL_CURSOR: &str = "invalid starting_after cursor";

/// The page size inside the thread's bound (`[api]`'s thread page), or the
/// refusal a caller outside it earns.
///
/// Every row here carries two bodies, so the thread's band is its own. Zero is
/// refused rather than clamped — a caller asking for no turns has made a
/// mistake, and an empty page would read as an empty thread.
fn requested_limit(raw: Option<&str>, ceiling: Ceiling) -> Result<i64, Refusal> {
    Limit::parse(raw, ceiling).map(i64::from).map_err(|_break| {
        Refusal::malformed_sentence(afd_http::paging::limit_sentence("limit must be", ceiling))
    })
}

/// The continuation this walk issued, or the refusal one it did not earns.
fn parse_cursor(raw: Option<&str>) -> Result<Option<Cursor>, Refusal> {
    raw.map(Cursor::decode)
        .transpose()
        .map_err(|_unminted| Refusal::malformed(DETAIL_CURSOR))
}

/// `GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages`.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "list_fleet_messages",
    summary = "List a fleet's chat thread with bodies",
    description = concat!(
        "Lists chat events newest first with request bodies and full replies. Pages hold at ",
        "most `limit` items and 512 KiB; the newest item is always included. Follow ",
        "`next_cursor` for more. Older waiting messages may also appear with status ",
        "`queued` and no reply.",
    ),
    params(
        afd_http::openapi::path::Fleet,
        ("starting_after" = Option<String>, Query, description = "Use the previous response's `next_cursor` unchanged."),
        ("limit" = Option<String>, Query),
        ("event_type" = Option<String>, Query, description = "Exact recorded event type, such as activity. Filtering happens before paging and excludes queued turns. Omit for the mixed thread, including queued messages."),
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = ThreadResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn thread<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(FleetPath { fleet_id }): Path<FleetPath>,
    RawQuery(query): RawQuery,
    filter: Result<Query<TurnFilter>, QueryRejection>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet_id(&fleet_id)?;
    let query = query.unwrap_or_default();
    let limit = requested_limit(parameter(&query, QUERY_LIMIT), services.pages().thread)?;
    let after = parse_cursor(parameter(&query, QUERY_STARTING_AFTER))?;
    let event_type = event_type(filter)?;

    // One row MORE than will be served, so has-more is a fact and not a guess.
    let fetched = services
        .events()
        .thread_for_fleet(
            &owned.workspace,
            &fleet,
            after.as_ref(),
            limit + 1,
            event_type.as_deref(),
        )
        .await
        .map_err(Refusal::at(EVENT_THREAD))?;

    let cap = usize::try_from(limit.max(0)).unwrap_or(usize::MAX);
    let visible = fetched.get(..cap).unwrap_or(&fetched);
    let uploads = load_uploads_for_turns(
        services.as_ref(),
        &owned.workspace,
        &fleet,
        visible,
        EVENT_THREAD,
    )
    .await?;

    Ok(Json(page_with_uploads(&fetched, limit, &uploads)).into_response())
}

/// One page of at most `limit` rows without upload metadata (used by unit tests).
#[cfg(test)]
fn page(fetched: &[TurnDetailRow], limit: i64) -> ThreadResponse<'_> {
    page_with_uploads(fetched, limit, &BTreeMap::new())
}

/// One page of at most `limit` rows, and the cursor that continues it.
fn page_with_uploads<'a>(
    fetched: &'a [TurnDetailRow],
    limit: i64,
    uploads: &BTreeMap<Uuid7, TurnUpload>,
) -> ThreadResponse<'a> {
    let cap = usize::try_from(limit.max(0)).unwrap_or(usize::MAX);
    let items = fetched.get(..cap).unwrap_or(fetched);
    let has_more = fetched.len() > items.len();
    ThreadResponse {
        items: items
            .iter()
            .map(|row| expanded_with_uploads(row, uploads))
            .collect(),
        // Never populated — see `ThreadResponse::total` on why the key stays.
        total: None,
        next_cursor: has_more
            .then(|| items.last())
            .flatten()
            .map(|last| Cow::Owned(Cursor::after(last.row.created_at, &last.row.turn_id).encode())),
    }
}

#[cfg(test)]
mod tests;
