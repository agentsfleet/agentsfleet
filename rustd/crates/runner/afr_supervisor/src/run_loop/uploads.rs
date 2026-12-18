//! Downloads, verifies, and places uploaded turn files into the run's sandbox.

use std::collections::HashSet;

use af_guest_wire::EntryKind;
use af_guest_wire::uploads::{UPLOADS_SUBDIR, relative_placed_path, sandbox_name};
use af_wire::run::{RunPayload, RunUpload};
use afr_agent::{PreparedUpload, UploadPlacement};
use afr_guest_client::GuestAgent;
use bytes::Bytes;

use crate::recovery::Transfers;

/// Whether the run carries any current-turn or history-turn upload descriptors.
#[must_use]
pub(super) fn has_uploads(payload: &RunPayload<'_>) -> bool {
    !payload.uploads.is_empty() || payload.history.iter().any(|turn| !turn.uploads.is_empty())
}

/// Fetches, SHA-256 verifies, and places every upload referenced by `payload`.
///
/// Never fails the run: individual fetch, digest, or sandbox-write failures
/// emit `upload_unplaced` (without filename or signed URL) and mark the item
/// unplaced. Current-turn verified bytes stay in memory even if sandbox write
/// fails so listed media kinds still reach the model.
pub(super) async fn prepare_run_uploads(
    run_id: &str,
    transfers: &Transfers,
    payload: &RunPayload<'_>,
    agent: Option<&dyn GuestAgent>,
) -> Vec<PreparedUpload> {
    let mut seen = HashSet::new();
    let mut items: Vec<(&RunUpload, bool)> = Vec::new();
    let needs_current_bytes = payload.event.event_type == af_wire::turn::TurnKind::Chat;
    for upload in &payload.uploads {
        if seen.insert(upload.id.as_str()) {
            items.push((upload, needs_current_bytes));
        }
    }
    for turn in &payload.history {
        for upload in &turn.uploads {
            if seen.insert(upload.id.as_str()) {
                items.push((upload, false));
            }
        }
    }
    let mut prepared = Vec::with_capacity(items.len());
    for (upload, is_current) in items {
        prepared.push(prepare_one(run_id, transfers, upload, is_current, agent).await);
    }
    prepared
}

async fn prepare_one(
    run_id: &str,
    transfers: &Transfers,
    upload: &RunUpload,
    is_current: bool,
    agent: Option<&dyn GuestAgent>,
) -> PreparedUpload {
    let file_name = sandbox_name(upload.name.as_deref());
    let dir_rel = format!("{UPLOADS_SUBDIR}/{}", upload.id);
    let file_rel = relative_placed_path(&upload.id, upload.name.as_deref());
    let already_placed = match agent {
        Some(guest) => is_present_at_size(guest, &dir_rel, &file_name, upload.size_bytes).await,
        None => false,
    };
    if let Some(reused) =
        try_reuse_placed(already_placed, is_current, agent, &file_rel, upload).await
    {
        return reused;
    }
    fetch_and_place(run_id, transfers, upload, is_current, agent, &file_rel).await
}

async fn try_reuse_placed(
    already_placed: bool,
    is_current: bool,
    agent: Option<&dyn GuestAgent>,
    file_rel: &str,
    upload: &RunUpload,
) -> Option<PreparedUpload> {
    if !already_placed {
        return None;
    }
    if !is_current {
        return Some(PreparedUpload {
            id: upload.id.clone(),
            placement: UploadPlacement::Placed,
            verified_bytes: None,
        });
    }
    read_existing_verified(agent, file_rel, upload)
        .await
        .map(|bytes| PreparedUpload {
            id: upload.id.clone(),
            placement: UploadPlacement::Placed,
            verified_bytes: Some(bytes),
        })
}

async fn fetch_and_place(
    run_id: &str,
    transfers: &Transfers,
    upload: &RunUpload,
    is_current: bool,
    agent: Option<&dyn GuestAgent>,
    file_rel: &str,
) -> PreparedUpload {
    if agent.is_none() && !is_current {
        log_unplaced(run_id, &upload.id, "sandbox unavailable");
        return unplaced(&upload.id, "sandbox unavailable", None);
    }
    let Some(url) = upload.url.as_deref() else {
        log_unplaced(run_id, &upload.id, "download link unavailable");
        return unplaced(&upload.id, "download link unavailable", None);
    };
    let Ok(raw) = transfers.download_upload(url, upload.size_bytes).await else {
        log_unplaced(run_id, &upload.id, "download failed");
        return unplaced(&upload.id, "download failed", None);
    };
    if af_core::etag::sha256_hex(&raw) != upload.sha256 {
        log_unplaced(run_id, &upload.id, "digest mismatch");
        return unplaced(&upload.id, "digest mismatch", None);
    }
    let verified = Bytes::from(raw);
    let current_bytes = is_current.then(|| verified.clone());
    let Some(guest) = agent else {
        log_unplaced(run_id, &upload.id, "sandbox unavailable");
        return unplaced(&upload.id, "sandbox unavailable", current_bytes);
    };
    match guest.write_file(file_rel, verified).await {
        Ok(()) => PreparedUpload {
            id: upload.id.clone(),
            placement: UploadPlacement::Placed,
            verified_bytes: current_bytes,
        },
        Err(_write_err) => {
            log_unplaced(run_id, &upload.id, "sandbox write failed");
            unplaced(&upload.id, "sandbox write failed", current_bytes)
        }
    }
}

async fn is_present_at_size(
    guest: &dyn GuestAgent,
    dir_rel: &str,
    file_name: &str,
    expected_size: u64,
) -> bool {
    guest.list_dir(dir_rel).await.is_ok_and(|listing| {
        listing.entries.iter().any(|entry| {
            entry.kind == EntryKind::File && entry.name == file_name && entry.size == expected_size
        })
    })
}

async fn read_existing_verified(
    agent: Option<&dyn GuestAgent>,
    file_rel: &str,
    upload: &RunUpload,
) -> Option<Bytes> {
    if upload.size_bytes > af_guest_wire::MAX_READ_BYTES {
        return None;
    }
    let guest = agent?;
    let content = guest.read_file(file_rel, upload.size_bytes).await.ok()?;
    if content.truncated
        || u64::try_from(content.data.len()).ok() != Some(upload.size_bytes)
        || af_core::etag::sha256_hex(&content.data) != upload.sha256
    {
        return None;
    }
    Some(content.data)
}

fn unplaced(id: &str, reason: &str, verified_bytes: Option<Bytes>) -> PreparedUpload {
    PreparedUpload {
        id: id.to_owned(),
        placement: UploadPlacement::Unplaced {
            reason: reason.to_owned(),
        },
        verified_bytes,
    }
}

fn log_unplaced(run_id: &str, upload_id: &str, reason: &'static str) {
    tracing::warn!(
        event = "upload_unplaced",
        run_id,
        upload_id,
        reason,
        "run upload could not be placed in sandbox"
    );
}

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
