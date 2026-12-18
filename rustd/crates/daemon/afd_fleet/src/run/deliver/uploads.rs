//! Fleet-scoped upload hydration and signed download link assembly at run issue.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_core::timing::MAX_RUN_SECONDS;
use af_crypto::entropy::Entropy;
use af_wire::run::{RunUpload, Turn};
use af_wire::turn::{TurnKind, uploads_of};
use afd_db::Db;

use crate::durable_task::storage::R2CheckpointStore;
use crate::upload::Uploads;

const EVENT_UPLOAD_LOOKUP_FAILED: &str = "run_upload_lookup_failed";
const EVENT_UPLOAD_SIGN_FAILED: &str = "run_upload_sign_failed";

/// Upload download link lifetime: full restore transfer budget plus one run window.
#[must_use]
pub(crate) fn link_lifetime(transfer_window: Duration) -> Duration {
    transfer_window.saturating_add(Duration::from_secs(MAX_RUN_SECONDS))
}

/// Resolves fleet-scoped stored upload metadata and signed download URLs for the
/// current turn and all history turns in one query.
///
/// Any upload ID outside `(workspace_id, fleet_id)` or lacking `stored_at` is
/// dropped. Signing failures omit `url` rather than failing run issue.
#[expect(
    clippy::too_many_arguments,
    reason = "single run-issue helper keeping all inputs explicit without wrapper boilerplate"
)]
pub(super) async fn resolve_run_uploads(
    pool: &Db,
    storage: Option<&R2CheckpointStore>,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    current_request_json: &str,
    current_kind: TurnKind,
    history: &mut [Turn<'_>],
    transfer_window: Duration,
) -> Vec<RunUpload> {
    let current_ids = if current_kind == TurnKind::Chat {
        uploads_of(current_request_json)
    } else {
        Vec::new()
    };
    let unique_ids = collect_unique_ids(&current_ids, history);
    if unique_ids.is_empty() {
        for turn in history {
            turn.uploads.clear();
        }
        return Vec::new();
    }
    let rows = match Uploads::new(pool.clone(), None, Entropy::new())
        .list_by_ids(workspace_id, fleet_id, &unique_ids)
        .await
    {
        Ok(rows) => rows,
        Err(failure) => {
            let Logged { error_code, reason } = failure.logged();
            let fleet = fleet_id.as_str();
            tracing::warn!(
                event = EVENT_UPLOAD_LOOKUP_FAILED,
                error_code,
                fleet_id = fleet,
                reason,
                "run issues without upload metadata; upload lookup failed"
            );
            for turn in history {
                turn.uploads.clear();
            }
            return Vec::new();
        }
    };

    let lifetime = link_lifetime(transfer_window);
    let mut resolved = HashMap::with_capacity(rows.len());
    for row in rows {
        let url = match storage {
            Some(store) => match store
                .sign_upload_download(workspace_id, &row.id, lifetime)
                .await
            {
                Ok(signed) => Some(signed),
                Err(failure) => {
                    let Logged { error_code, reason } = failure.logged();
                    let fleet = fleet_id.as_str();
                    let upload = row.id.as_str();
                    tracing::warn!(
                        event = EVENT_UPLOAD_SIGN_FAILED,
                        error_code,
                        fleet_id = fleet,
                        upload_id = upload,
                        reason,
                        "upload link signing failed; omitting url so run continues"
                    );
                    None
                }
            },
            None => None,
        };
        let id = row.id.as_str().to_owned();
        resolved.insert(
            id.clone(),
            RunUpload {
                id,
                name: row.name,
                media_type: row.media_type,
                size_bytes: row.size_bytes,
                sha256: row.sha256,
                url,
            },
        );
    }

    for turn in history {
        let hydrated: Vec<RunUpload> = turn
            .uploads
            .iter()
            .filter_map(|stub| resolved.get(&stub.id).cloned())
            .collect();
        turn.uploads = hydrated;
    }
    current_ids
        .iter()
        .filter_map(|id| resolved.get(id).cloned())
        .collect()
}

fn collect_unique_ids(current_ids: &[String], history: &[Turn<'_>]) -> Vec<Uuid7> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let all_raw = current_ids.iter().map(String::as_str).chain(
        history
            .iter()
            .flat_map(|turn| turn.uploads.iter().map(|upload| upload.id.as_str())),
    );
    for raw in all_raw {
        if let Ok(parsed) = Uuid7::parse(raw)
            && seen.insert(parsed.clone())
        {
            out.push(parsed);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::link_lifetime;

    #[test]
    fn an_upload_link_is_still_valid_after_a_restore_that_used_its_whole_budget() {
        assert_eq!(
            link_lifetime(Duration::from_mins(15)),
            Duration::from_mins(75),
            "default 15m transfer window plus 60m MAX_RUN_SECONDS yields 75m"
        );
        assert_eq!(
            link_lifetime(Duration::from_mins(90)),
            Duration::from_mins(150),
            "90m transfer window plus 60m MAX_RUN_SECONDS yields 150m"
        );
    }
}
