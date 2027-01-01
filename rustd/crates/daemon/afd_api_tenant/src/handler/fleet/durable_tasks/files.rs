//! Tenant-plane read-only paginated listing and streaming download of workspace
//! files from a durable task's latest committed checkpoint.

use std::sync::Arc;

use af_wire::durable_task::DurableTaskFileDownloadQuery;
#[cfg(feature = "openapi")]
use af_wire::durable_task::DurableTaskFilesResponse;
use afd_fleet::durable_task::{CheckpointFileCaller, DurableTaskScope};
use afd_http::handler::Refusal;
use axum::{
    Json,
    body::Body,
    extract::{Path, RawQuery, State},
    response::{IntoResponse as _, Response},
};
use http::{HeaderMap, header};

use super::input::{self, DurableTaskPath};
use crate::{
    auth::WorkspaceContext,
    handler::{decoded_parameter, fleet::detail::parse_fleet_id, turn::download::serve},
    services::TenantPlane,
};

const EVENT_FILES: &str = "fleet_task_files_failed";
const MALFORMED_PATH: &str = "Invalid task file path";
const MALFORMED_CURSOR: &str = "Invalid task file cursor";

#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/durable_tasks/{durable_task_id}/files",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "list_fleet_durable_task_files",
    summary = "List workspace files captured in a durable task checkpoint",
    description = "Returns one sorted page of workspace-relative entries from the task's latest committed checkpoint (never private history objects). When no readable checkpoint exists or it expired past retention, returns an empty items array with total=null.",
    params(
        afd_http::openapi::path::Fleet,
        ("durable_task_id" = String, Path, description = "Durable task UUIDv7."),
        ("starting_after" = Option<String>, Query, description = "Exclusive workspace path from the previous page's next_cursor."),
        ("limit" = Option<u32>, Query, minimum = 1, maximum = 100, description = "Page size; defaults to 50."),
    ),
    responses(
        (status = 200, body = DurableTaskFilesResponse, description = "Durable task checkpoint file listing"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(DurableTaskPath {
        fleet_id,
        durable_task_id,
    }): Path<DurableTaskPath>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let scope = DurableTaskScope {
        workspace_id: owned.workspace,
        fleet_id: parse_fleet_id(&fleet_id)?,
    };
    let task = input::task(&durable_task_id)?;
    let raw = query.as_deref().unwrap_or_default();
    let limit = input::limit(raw, services.pages().list, "Task file page limit must be")?;
    let after = parse_relative_path(raw, "starting_after", MALFORMED_CURSOR)?;
    let listed = services
        .tasks()
        .list_checkpoint_files(
            CheckpointFileCaller::Scope(&scope),
            &task,
            after.as_deref(),
            limit,
        )
        .await
        .map_err(Refusal::conflict_or_at(EVENT_FILES, conflict))?;
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(listed)).into_response())
}

#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/durable_tasks/{durable_task_id}/files/download",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "download_fleet_durable_task_file",
    summary = "Download one workspace file from a durable task checkpoint",
    description = "Streams and verifies one regular file from the durable task's latest committed checkpoint without exposing bucket URLs or checkpoint keys. Supports single byte ranges.",
    params(
        afd_http::openapi::path::Fleet,
        ("durable_task_id" = String, Path, description = "Durable task UUIDv7."),
        DurableTaskFileDownloadQuery,
    ),
    responses(
        (status = 200, description = "Verified attachment", body = String, content_type = "application/octet-stream"),
        (status = 206, description = "Single byte range", body = String, content_type = "application/octet-stream"),
        (status = 416, description = "Unsatisfiable byte range"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 503, description = "Checkpoint storage unavailable"),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn download<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(DurableTaskPath {
        fleet_id,
        durable_task_id,
    }): Path<DurableTaskPath>,
    RawQuery(query): RawQuery,
    request: HeaderMap,
) -> Result<Response, Refusal> {
    let scope = DurableTaskScope {
        workspace_id: owned.workspace,
        fleet_id: parse_fleet_id(&fleet_id)?,
    };
    let task = input::task(&durable_task_id)?;
    let raw = query.as_deref().unwrap_or_default();
    let path = parse_relative_path(raw, "path", MALFORMED_PATH)?
        .ok_or_else(|| Refusal::malformed(MALFORMED_PATH))?;
    let reader = services
        .tasks()
        .open_checkpoint_file(CheckpointFileCaller::Scope(&scope), &task, &path)
        .await
        .map_err(Refusal::conflict_or_at(EVENT_FILES, conflict))?;
    let name = reader.path.rsplit('/').next().map(str::to_owned);
    let size = reader.size;
    serve(name.as_deref(), &request, size, async move |start, end| {
        let stream = reader
            .stream(start, end)
            .await
            .map_err(Refusal::conflict_or_at(EVENT_FILES, conflict))?;
        Ok(Body::from_stream(stream))
    })
    .await
}

fn parse_relative_path(
    raw: &str,
    name: &str,
    detail: &'static str,
) -> Result<Option<String>, Refusal> {
    let Some(path) = decoded_parameter(raw, name).map_err(|_invalid| Refusal::malformed(detail))?
    else {
        return Ok(None);
    };
    let validated = garde::Unvalidated::new(DurableTaskFileDownloadQuery {
        path: path.into_owned(),
    })
    .validate()
    .map_err(|_invalid| Refusal::malformed(detail))?;
    Ok(Some(validated.into_inner().path))
}

fn conflict(error: &afd_fleet::Error) -> Option<&'static str> {
    (error.code() == af_core::error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE)
        .then_some("incompatible")
}
