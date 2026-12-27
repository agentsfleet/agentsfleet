//! Fleet-scoped upload hydration and signed download link assembly at run issue.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_wire::run::{RunUpload, Turn};
use af_wire::turn::{TurnKind, uploads_of};
#[cfg(test)]
use afd_db::Db;

use super::ContextConn;
use crate::durable_task::storage::R2CheckpointStore;
use crate::upload::{StoredUpload, Uploads};

const EVENT_UPLOAD_LOOKUP_FAILED: &str = "run_upload_lookup_failed";
const EVENT_UPLOAD_SIGN_FAILED: &str = "run_upload_sign_failed";

/// How long a run may still fetch an attached file once its restore had its
/// whole transfer window.
// limit: FS12
const FETCH_WINDOW: Duration = Duration::from_hours(1);

/// Upload download link lifetime: full restore transfer budget plus one fetch window.
#[must_use]
pub(crate) const fn link_lifetime(transfer_window: Duration) -> Duration {
    transfer_window.saturating_add(FETCH_WINDOW)
}

/// Upload metadata fetched from Postgres while holding the assignment's
/// single connection, before the connection is dropped and R2 signing runs.
pub(super) enum PendingUploads {
    /// No upload rows needed or lookup degraded cleanly.
    Empty,
    /// Checkpointed continuation carries every stored fleet upload in order.
    Fleet(Vec<StoredUpload>),
    /// Ordinary turn carries stored rows matching `current_ids` and `history`.
    Turns {
        current_ids: Vec<String>,
        rows: Vec<StoredUpload>,
    },
}

/// Fetches fleet-scoped upload metadata on `conn` without holding it across R2 signing.
pub(super) async fn load_for_assignment(
    conn: &mut ContextConn<'_>,
    checked: &crate::run::pull::CheckedFleetWork,
    has_turn_resume: bool,
    history: &mut [Turn<'_>],
) -> PendingUploads {
    let checkpointed_continuation = checked.event_type == TurnKind::Continuation && has_turn_resume;
    load_uploads(
        conn,
        &checked.acquired.workspace_id,
        &checked.acquired.fleet_id,
        &checked.acquired.request_json,
        checked.event_type,
        checkpointed_continuation,
        history,
    )
    .await
}

/// Signs download URLs for previously fetched upload rows and hydrates `history` in place.
///
/// Called only after the assignment's database connection has been dropped.
pub(super) async fn sign_for_assignment(
    storage: Option<&R2CheckpointStore>,
    checked: &crate::run::pull::CheckedFleetWork,
    pending: PendingUploads,
    history: &mut [Turn<'_>],
    transfer_window: Duration,
) -> Vec<RunUpload> {
    sign_loaded(
        storage,
        &checked.acquired.workspace_id,
        &checked.acquired.fleet_id,
        pending,
        history,
        link_lifetime(transfer_window),
    )
    .await
}

/// Resolves fleet-scoped stored upload metadata and signed download URLs for the
/// current turn, history turns, or checkpointed continuations in one query and one
/// storage signing session.
///
/// Any upload ID outside `(workspace_id, fleet_id)` or lacking `stored_at` is
/// dropped. Signing failures omit `url` rather than failing run issue.
#[cfg(test)]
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
    checkpointed_continuation: bool,
    history: &mut [Turn<'_>],
    transfer_window: Duration,
) -> Vec<RunUpload> {
    let mut conn = ContextConn::new(pool);
    let pending = load_uploads(
        &mut conn,
        workspace_id,
        fleet_id,
        current_request_json,
        current_kind,
        checkpointed_continuation,
        history,
    )
    .await;
    drop(conn);
    sign_loaded(
        storage,
        workspace_id,
        fleet_id,
        pending,
        history,
        link_lifetime(transfer_window),
    )
    .await
}

async fn load_uploads(
    conn: &mut ContextConn<'_>,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    current_request_json: &str,
    current_kind: TurnKind,
    checkpointed_continuation: bool,
    history: &mut [Turn<'_>],
) -> PendingUploads {
    if checkpointed_continuation {
        let Some(rows) = load_fleet_uploads(conn, workspace_id, fleet_id).await else {
            return PendingUploads::Empty;
        };
        return PendingUploads::Fleet(rows);
    }
    let current_ids = if current_kind == TurnKind::Chat {
        uploads_of(current_request_json)
    } else {
        Vec::new()
    };
    let unique_ids = collect_unique_ids(&current_ids, history);
    if unique_ids.is_empty() {
        clear_history_uploads(history);
        return PendingUploads::Empty;
    }
    let Some(rows) = load_upload_rows(conn, workspace_id, fleet_id, &unique_ids).await else {
        clear_history_uploads(history);
        return PendingUploads::Empty;
    };
    PendingUploads::Turns { current_ids, rows }
}

async fn sign_loaded(
    storage: Option<&R2CheckpointStore>,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    pending: PendingUploads,
    history: &mut [Turn<'_>],
    lifetime: Duration,
) -> Vec<RunUpload> {
    match pending {
        PendingUploads::Empty => Vec::new(),
        PendingUploads::Fleet(rows) => {
            let ordered: Vec<String> = rows.iter().map(|row| row.id.as_str().to_owned()).collect();
            let resolved = sign_uploads(storage, workspace_id, fleet_id, rows, lifetime).await;
            ordered
                .iter()
                .filter_map(|id| resolved.get(id).cloned())
                .collect()
        }
        PendingUploads::Turns { current_ids, rows } => {
            let resolved = sign_uploads(storage, workspace_id, fleet_id, rows, lifetime).await;
            hydrate_turns(&current_ids, history, &resolved)
        }
    }
}

async fn load_upload_rows(
    conn: &mut ContextConn<'_>,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    unique_ids: &[Uuid7],
) -> Option<Vec<StoredUpload>> {
    let result = match conn.get().await {
        Ok(connection) => {
            Uploads::list_by_ids_on(connection, workspace_id, fleet_id, unique_ids).await
        }
        Err(failure) => Err(failure),
    };
    match result {
        Ok(rows) => Some(rows),
        Err(failure) => {
            log_lookup_failure(fleet_id, &failure);
            None
        }
    }
}

async fn load_fleet_uploads(
    conn: &mut ContextConn<'_>,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
) -> Option<Vec<StoredUpload>> {
    let result = match conn.get().await {
        Ok(connection) => Uploads::list_for_fleet_on(connection, workspace_id, fleet_id).await,
        Err(failure) => Err(failure),
    };
    match result {
        Ok(rows) => Some(rows),
        Err(failure) => {
            log_lookup_failure(fleet_id, &failure);
            None
        }
    }
}

fn log_lookup_failure(fleet_id: &Uuid7, failure: &crate::Error) {
    let Logged { error_code, reason } = failure.logged();
    let (event, fleet_id) = (EVENT_UPLOAD_LOOKUP_FAILED, fleet_id.as_str());
    tracing::warn!(event, error_code, fleet_id, reason); // log-id-allowed: operator upload audit event
}

async fn sign_uploads(
    storage: Option<&R2CheckpointStore>,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    rows: Vec<StoredUpload>,
    lifetime: Duration,
) -> HashMap<String, RunUpload> {
    let session = match storage {
        Some(store) if !rows.is_empty() => match store.session().await {
            Ok(session) => Some(session),
            Err(failure) => {
                log_sign_failure(fleet_id, None, &failure);
                None
            }
        },
        _ => None,
    };
    let mut resolved = HashMap::with_capacity(rows.len());
    for row in rows {
        let url = match session.as_ref() {
            Some(active) => match active.download(workspace_id, &row.id, lifetime).await {
                Ok(auth) => Some(auth.url),
                Err(failure) => {
                    log_sign_failure(fleet_id, Some(&row.id), &failure);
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
    resolved
}

fn log_sign_failure(fleet_id: &Uuid7, upload_id: Option<&Uuid7>, failure: &crate::Error) {
    let Logged { error_code, reason } = failure.logged();
    let (event, fleet_id, upload_id) = (
        EVENT_UPLOAD_SIGN_FAILED,
        fleet_id.as_str(),
        upload_id.map(Uuid7::as_str),
    );
    tracing::warn!(event, error_code, fleet_id, upload_id, reason); // log-id-allowed: operator upload audit event
}

fn hydrate_turns(
    current_ids: &[String],
    history: &mut [Turn<'_>],
    resolved: &HashMap<String, RunUpload>,
) -> Vec<RunUpload> {
    for turn in history {
        turn.uploads = turn
            .uploads
            .iter()
            .filter_map(|stub| resolved.get(&stub.id).cloned())
            .collect();
    }
    current_ids
        .iter()
        .filter_map(|id| resolved.get(id).cloned())
        .collect()
}

fn clear_history_uploads(history: &mut [Turn<'_>]) {
    for turn in history {
        turn.uploads.clear();
    }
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
#[path = "uploads_tests.rs"]
mod tests;
