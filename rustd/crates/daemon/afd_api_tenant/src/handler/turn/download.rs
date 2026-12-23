//! Serve only verified bytes referenced by this stored turn.
use std::fmt::Write as _;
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
    fleet_id: String,
    turn_id: String,
    upload_id: String,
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
    let fleet = parse_fleet(&path.fleet_id)?;
    let turn = Uuid7::parse(&path.turn_id).map_err(|_| missing())?;
    let id = Uuid7::parse(&path.upload_id).map_err(|_| missing())?;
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
            disposition(upload.name.as_deref()),
        ),
        (header::CONTENT_LENGTH, upload.size_bytes.to_string()),
        (header::CACHE_CONTROL, "private, no-store".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    Ok((headers, bytes).into_response())
}

// Use a fixed ASCII fallback. Only the encoded leaf may depend on user input.
fn disposition(name: Option<&str>) -> String {
    let leaf = name
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim();
    let mut value = "attachment; filename=\"download\"; filename*=UTF-8''".to_owned();
    if matches!(leaf, "" | "." | "..") {
        value.push_str("download");
        return value;
    }
    for byte in leaf.bytes().filter(|b| !b.is_ascii_control()) {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            value.push(char::from(byte));
        } else {
            let _ = write!(value, "%{byte:02X}");
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::disposition;

    #[test]
    fn disposition_keeps_only_a_header_safe_leaf() {
        let value = disposition(Some("../dir\\résumé \"1\"\r\n.pdf"));
        assert!(value.ends_with("UTF-8''r%C3%A9sum%C3%A9%20%221%22.pdf"));
        assert_eq!(disposition(None), disposition(Some("..")));
    }
}
