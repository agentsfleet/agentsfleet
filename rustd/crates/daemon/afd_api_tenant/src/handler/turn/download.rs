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

#[derive(Deserialize)]
pub(crate) struct ArtifactPath {
    #[serde(rename = "fleet_id")]
    fleet: String,
    #[serde(rename = "turn_id")]
    turn: String,
    #[serde(rename = "artifact_id")]
    artifact: String,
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
        (status = 206, description = "Single byte range", body = String, content_type = "application/octet-stream"),
        (status = 416, description = "Unsatisfiable byte range"),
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
    request: http::HeaderMap,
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
    Ok(serve(upload.name.as_deref(), &request, bytes))
}

/// Download a generated file without disclosing a bucket URL to the reader.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}/artifacts/{artifact_id}/download",
    tag = afd_http::openapi::tag::FLEETS,
    operation_id = "download_fleet_turn_artifact",
    summary = "Download a file generated during a turn",
    params(
        afd_http::openapi::path::Turn,
        ("artifact_id" = String, Path, description = "Generated file identifier on this turn."),
    ),
    responses(
        (status = 200, description = "Verified attachment", body = String, content_type = "application/octet-stream"),
        (status = 206, description = "Single byte range", body = String, content_type = "application/octet-stream"),
        (status = 416, description = "Unsatisfiable byte range"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 503, description = "Upload storage unavailable"),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn generated<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Path(path): Path<ArtifactPath>,
    request: http::HeaderMap,
) -> Result<Response, Refusal> {
    let fleet = parse_fleet(&path.fleet)?;
    let turn = Uuid7::parse(&path.turn).map_err(|_text| missing())?;
    let id = Uuid7::parse(&path.artifact).map_err(|_text| missing())?;
    let (upload, bytes) = services
        .uploads()
        .artifact(&owned.workspace, &fleet, &turn, &id)
        .await
        .map_err(Refusal::at(EVENT))?
        .ok_or_else(missing)?;
    Ok(serve(upload.name.as_deref(), &request, bytes))
}

fn serve(name: Option<&str>, request: &http::HeaderMap, bytes: axum::body::Bytes) -> Response {
    use http::StatusCode;
    let length = bytes.len();
    let mut status = StatusCode::OK;
    let mut headers = vec![
        (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            afd_http::handler::encoding::attachment_disposition(name),
        ),
        (header::ACCEPT_RANGES, "bytes".to_owned()),
        (header::CACHE_CONTROL, "private, no-store".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    let body = if let Some(raw) = request.get(header::RANGE) {
        let Some((start, end)) = raw
            .to_str()
            .ok()
            .filter(|_| request.get_all(header::RANGE).iter().nth(1).is_none())
            .and_then(|value| range(value, length))
        else {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [
                    (header::CONTENT_RANGE, format!("bytes */{length}")),
                    (header::CACHE_CONTROL, "private, no-store".to_owned()),
                ],
            )
                .into_response();
        };
        status = StatusCode::PARTIAL_CONTENT;
        headers.push((
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{length}"),
        ));
        bytes.slice(start..=end)
    } else {
        bytes
    };
    headers.push((header::CONTENT_LENGTH, body.len().to_string()));
    let mut response = (status, body).into_response();
    for (key, value) in headers {
        if let Ok(parsed) = http::HeaderValue::try_from(value) {
            response.headers_mut().insert(key, parsed);
        }
    }
    response
}

fn range(raw: &str, length: usize) -> Option<(usize, usize)> {
    let last = length.checked_sub(1)?;
    let (left, right) = raw.strip_prefix("bytes=")?.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<usize>().ok())
            .flatten()
    };
    if left.is_empty() {
        let count = number(right)?;
        return (count > 0).then_some((length.saturating_sub(count), last));
    }
    let start = number(left)?;
    let end = if right.is_empty() {
        last
    } else {
        number(right)?.min(last)
    };
    (start <= end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    #[test]
    fn single_ranges_only() {
        for (raw, expected) in [
            ("bytes=0-0", Some((0, 0))),
            ("bytes=-2", Some((2, 3))),
            ("bytes=1-", Some((1, 3))),
            ("bytes=1-999", Some((1, 3))),
            ("bytes=-0", None),
            ("bytes=4-", None),
            ("bytes=2-1", None),
            ("bytes=0-1,3-4", None),
        ] {
            assert_eq!(super::range(raw, 4), expected);
        }
        assert_eq!(super::range("bytes=0-", 0), None);
    }
}
