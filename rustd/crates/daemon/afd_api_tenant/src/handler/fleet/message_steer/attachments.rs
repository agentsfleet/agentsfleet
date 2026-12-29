//! Read a multipart steer, reserving new files only for active senders.

use af_core::{error_code, id::Uuid7};
use afd_fleet::upload::{StoreUploadInput, UploadConflictKind, Uploads};
use afd_http::handler::{Refusal, multipart};
use axum::extract::Request;

use crate::services::TenantPlane;

use super::input::{DETAIL_MESSAGE_EMPTY, read_multipart_request};
use super::{Admission, STATE_ADMITTED, reply_destination, require_active};

const EVENT_UPLOAD_STEER: &str = "fleet_steer_upload_failed";

pub(super) async fn read_multipart_message<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    fleet: &Uuid7,
    request: Request,
) -> Result<(String, Option<String>, Vec<Uuid7>, Option<Uuid7>), Refusal> {
    // Scope-check fleet ownership and active status BEFORE reading a single byte
    // of the multipart body so archived/deleted fleets never orphan R2 uploads.
    require_active(services, workspace, fleet, None).await?;
    let ((message, operation, source), mut form) =
        multipart::open_multipart(request, read_multipart_request).await?;
    let (reply_to, admission) = reply_destination(
        services,
        workspace,
        fleet,
        source.as_deref(),
        Some(operation.as_str()),
    )
    .await?;
    let mut upload_ids = Vec::new();
    let mut index = 0_usize;
    while let Some(part) = multipart::next_file_part(&mut form, || {
        ensure_storage_ready(services.uploads(), workspace, fleet)
    })
    .await?
    {
        let id = store_steer_part(
            services.uploads(),
            workspace,
            fleet,
            &operation,
            index,
            part,
            admission,
        )
        .await?;
        upload_ids.push(id);
        index += 1;
    }
    if message.is_empty() && upload_ids.is_empty() {
        return Err(Refusal::malformed(DETAIL_MESSAGE_EMPTY));
    }
    Ok((message, Some(operation.to_string()), upload_ids, reply_to))
}

fn ensure_storage_ready(
    uploads: &Uploads,
    workspace: &Uuid7,
    fleet: &Uuid7,
) -> Result<(), Refusal> {
    if uploads.is_configured() {
        Ok(())
    } else {
        uploads.log_storage_unavailable(workspace, Some(fleet));
        Err(Refusal::coded(
            error_code::UPLOAD_STORAGE_UNAVAILABLE,
            afd_fleet::error::detail::DETAIL_UPLOAD_STORAGE_UNAVAILABLE,
        ))
    }
}

async fn store_steer_part(
    uploads: &Uploads,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    operation_id: &Uuid7,
    part_index: usize,
    part: multipart::UploadedPart,
    admission: Admission,
) -> Result<Uuid7, Refusal> {
    let input = StoreUploadInput {
        workspace_id: workspace_id.clone(),
        fleet_id: fleet_id.clone(),
        operation_id: operation_id.clone(),
        part_index,
        conflict_kind: UploadConflictKind::Message,
        name: part.name,
        declared_media_type: part.declared_media_type,
        bytes: part.bytes,
    };
    match admission {
        Admission::MayStore => uploads.store_part(input).await.map(|stored| stored.id),
        Admission::ReplayOnly => uploads.replay_message_part(&input).await,
    }
    .map_err(|error| {
        if error.code() == error_code::AGENTSFLEET_OPERATION_CONFLICT {
            Refusal::conflict_at(EVENT_UPLOAD_STEER, STATE_ADMITTED)(error)
        } else {
            Refusal::at(EVENT_UPLOAD_STEER)(error)
        }
    })
}
