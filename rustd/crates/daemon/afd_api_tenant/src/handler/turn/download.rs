//! Serve only verified bytes referenced by this stored turn.
use std::sync::Arc;

use af_core::{error_code, id::Uuid7};
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::header;
use serde::Deserialize;

use super::{DETAIL_TURN_NOT_FOUND, parse_fleet};
use crate::auth::WorkspaceContext;
use crate::handler::Refusal;
use crate::services::TenantPlane;

const EVENT: &str = "fleet_turn_upload_download_failed";

#[derive(Deserialize)]
pub(crate) struct UploadPath {
    #[serde(rename = "fleet_id")]
    fleet: String,
    #[serde(rename = "turn_id")]
    turn: String,
    #[serde(rename = "upload_id")]
    upload: String,
}

fn missing() -> Refusal {
    Refusal::coded(error_code::TURN_NOT_FOUND, DETAIL_TURN_NOT_FOUND)
}

/// Download a sent upload without disclosing a bucket URL to the reader.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}/uploads/{upload_id}/download",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "download_fleet_turn_upload",
    summary = "Download a file sent with a turn",
    params(
        afd_http::openapi::path::Turn,
        ("upload_id" = String, Path, description = "Stored upload identifier on this turn."),
    ),
    responses(
        (status = 200, description = "Verified attachment", body = String, content_type = "application/octet-stream"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 503, description = "Upload storage unavailable"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn read<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(path): Path<UploadPath>,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet(&path.fleet)?;
    let turn = Uuid7::parse(&path.turn).map_err(|_text| missing())?;
    let id = Uuid7::parse(&path.upload).map_err(|_text| missing())?;
    let (upload, bytes) = services
        .uploads()
        .download(&owned.workspace, &fleet, &turn, &id)
        .await
        .map_err(Refusal::at(EVENT))?
        .ok_or_else(missing)?;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            afd_http::handler::encoding::attachment_disposition(upload.name.as_deref()),
        ),
        (header::CONTENT_LENGTH, upload.size_bytes.to_string()),
        (header::CACHE_CONTROL, "private, no-store".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    Ok((headers, bytes).into_response())
}
