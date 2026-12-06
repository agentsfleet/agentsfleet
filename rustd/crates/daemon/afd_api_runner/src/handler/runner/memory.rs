//! `GET|POST /v1/runners/me/runs/{run_id}/memory` — what a fleet remembers.
//!
//! # The runner NAMES the run
//!
//! Every memory call names the run holding its row; the control plane derives
//! the fleet from the run row and proves the calling run's fence on its own
//! `thread.threads` row (`COALESCE(durable_task_id, fleet_id)`).
//!
//! # Two verbs, one path, different authorization
//!
//! GET asks whether this runner holds `run_id` live and current on its row.
//! POST asks that AND fences the presented token, because it writes. Both
//! refusals are decided in `afd_fleet` — this layer supplies the identity and
//! renders the answer.

use std::sync::Arc;

use af_core::error_code;
use af_wire::memory::{MemoryCaptureResponse, MemoryPushRequest, MemoryRecallRequest};
use afd_http::handler::Refusal;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use garde::Validate as _;

use super::schedule::run;
use crate::auth::RunnerIdentity;
use crate::handler::malformed;
use crate::services::{RunPlane as _, RunnerPlane};

/// The scoped event a failed load is logged under.
const EVENT_LOAD: &str = "runner_memory_load_failed";

/// The scoped event a failed capture is logged under.
const EVENT_CAPTURE: &str = "runner_memory_capture_failed";

/// The refusal a body this daemon cannot read earns.
const DETAIL_MALFORMED: &str = "Malformed memory body";

/// The scoped event a failed recall is logged under.
const EVENT_RECALL: &str = "runner_memory_recall_failed";

/// The refusal a recall body this daemon cannot read, or will not search, earns.
const DETAIL_RECALL_MALFORMED: &str = "Malformed memory recall body";

/// The `current_state` a fenced memory verb names: the row has moved past
/// the run, or the token is not the run's own.
const STATE_SUPERSEDED: &str = "superseded";

/// Seeds a run with its fleet's memory window.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_MEMORY,
    tag = afd_http::openapi::tag::MEMORY,
    operation_id = "runner_load_memory",
    summary = "Load what a fleet remembers",
    description = concat!(
        "Loads the held run's fleet memory at the start of a run. Requires the calling ",
        "run's live assignment. Replaced assignments return 409 `UZ-RUN-005` with `superseded`.",
    ),
    params(
        afd_http::openapi::path::Run,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = af_wire::memory::MemoryLoadResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn load<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
) -> Response {
    let run_id = match run(&run_id) {
        Ok(run_id) => run_id,
        Err(refused) => return refused.into_response(),
    };
    match services.runs().load(runner.id(), &run_id).await {
        Ok(loaded) => Json(loaded).into_response(),
        Err(error) => Refusal::conflict_or_at(EVENT_LOAD, conflict_state)(error).into_response(),
    }
}

/// Searches a fleet's memory past the window a run was seeded with.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_MEMORY_RECALL,
    tag = afd_http::openapi::tag::MEMORY,
    operation_id = "runner_recall_memory",
    summary = "Search what a fleet remembers",
    description = concat!(
        "Searches memory keys and content without case sensitivity, with key matches first. ",
        "Shared entries are included when permitted and identify the fleet that wrote them. ",
        "Replaced assignments return 409 `UZ-RUN-005` with `superseded`.",
    ),
    request_body = MemoryRecallRequest<'_>,
    params(
        afd_http::openapi::path::Run,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = af_wire::memory::MemoryRecallResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn recall<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Response {
    let run_id = match run(&run_id) {
        Ok(run_id) => run_id,
        Err(refused) => return refused.into_response(),
    };
    let Ok(request) = afd_http::handler::read_strict_body::<MemoryRecallRequest<'_>>(&body) else {
        return malformed(DETAIL_RECALL_MALFORMED);
    };
    if request.validate().is_err() {
        return malformed(DETAIL_RECALL_MALFORMED);
    }
    match services.runs().recall(runner.id(), &run_id, &request).await {
        Ok(recalled) => Json(recalled).into_response(),
        Err(error) => Refusal::conflict_or_at(EVENT_RECALL, conflict_state)(error).into_response(),
    }
}

/// Persists what a run learned.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = af_wire::paths::RUN_MEMORY,
    tag = afd_http::openapi::tag::MEMORY,
    operation_id = "runner_capture_memory",
    summary = "Capture what a fleet learned",
    description = concat!(
        "Saves memory learned during this run and reports stored and skipped entries. A ",
        "replaced assignment or incorrect assignment token returns 409 `UZ-RUN-005` with ",
        "`superseded`.",
    ),
    request_body = MemoryPushRequest<'_>,
    params(
        afd_http::openapi::path::Run,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = MemoryCaptureResponse),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn capture<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Response {
    let run_id = match run(&run_id) {
        Ok(run_id) => run_id,
        Err(refused) => return refused.into_response(),
    };
    // Borrowed out of `body`: every delta's content goes straight into a column.
    // Strict because a delta is also what load answers with, and the runner
    // reads that leniently; a pushed delta still carries exactly three keys.
    let Ok(request) = afd_http::handler::read_strict_body::<MemoryPushRequest<'_>>(&body) else {
        return malformed(DETAIL_MALFORMED);
    };

    match services
        .runs()
        .capture(runner.id(), &run_id, &request, services.now())
        .await
    {
        // The tallies only; the sweep and eviction counts stay in the log,
        // being the daemon's housekeeping rather than a fact about this
        // request. `MemoryCaptureResponse` carries the reasoning for the two
        // that survive.
        Ok(counted) => Json(MemoryCaptureResponse {
            stored: counted.stored,
            skipped: counted.skipped,
        })
        .into_response(),
        Err(error) => Refusal::conflict_or_at(EVENT_CAPTURE, conflict_state)(error).into_response(),
    }
}

/// The state a refused memory verb is in, when the refusal is a conflict: a
/// 409 names the state that refuses it.
fn conflict_state(error: &afd_fleet::Error) -> Option<&'static str> {
    (error.code() == error_code::RUN_STALE_FENCING_TOKEN).then_some(STATE_SUPERSEDED)
}

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use super::{STATE_SUPERSEDED, conflict_state};

    /// The stale-fence refusal is a conflict naming `superseded`; a refusal
    /// that is not a conflict names none, and renders as every other does.
    #[test]
    fn only_the_stale_fence_refusal_names_a_conflict_state() {
        assert_eq!(
            conflict_state(&afd_fleet::Error::stale_fence()),
            Some(STATE_SUPERSEDED)
        );
        assert_eq!(conflict_state(&afd_fleet::Error::run_not_found()), None);
        assert_eq!(conflict_state(&afd_fleet::Error::mint_unconfigured()), None);
    }
}
