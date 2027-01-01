//! Runner-plane read-only paginated inspection and streaming download of
//! workspace files from a same-fleet durable task's latest committed checkpoint.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_validate::Sentences;
#[cfg(feature = "openapi")]
use af_wire::durable_task::DurableTaskFilesResponse;
use af_wire::durable_task::{RunnerDurableTaskFileDownloadQuery, RunnerDurableTaskFilesQuery};
use afd_fleet::durable_task::{CheckpointFileCaller, DurableTaskRun};
use afd_http::handler::{Refusal, encoding::decode_form, parse_id};
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, RawQuery, State, rejection::QueryRejection},
    response::{IntoResponse as _, Response},
};
use http::{StatusCode, header};

use crate::{auth::RunnerIdentity, services::RunnerPlane};

const EVENT: &str = "runner_task_files_failed";
const DETAIL_RUN_ID: &str = "run_id must be a UUIDv7";
const DETAIL_DURABLE_TASK_ID: &str = "durable_task_id must be a UUIDv7";
const MALFORMED: &str = "Invalid task files query";
const DETAIL_FENCE: &str = "fencing_token exceeds its supported bound";
const DETAIL_PATH: &str = "Invalid task file path";
const DETAIL_CURSOR: &str = "Invalid task file cursor";
const SENTENCES: Sentences = Sentences::new(
    &[
        ("fencing_token", DETAIL_FENCE),
        ("path", DETAIL_PATH),
        ("starting_after", DETAIL_CURSOR),
    ],
    MALFORMED,
);

#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_DURABLE_TASK_FILES,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_durable_task_files_list",
    summary = "List workspace files in a same-fleet durable task checkpoint",
    description = "Requires an active fenced run on the same fleet. Returns one sorted page of workspace entries (never private history objects) with total=null when no readable checkpoint exists.",
    params(
        ("run_id" = String, Path, description = "Active run UUIDv7."),
        ("durable_task_id" = String, Path, description = "Same-fleet durable task UUIDv7."),
        RunnerDurableTaskFilesQuery,
    ),
    responses(
        (status = 200, body = DurableTaskFilesResponse, description = "Checkpoint workspace file listing"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn list<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run, task)): Path<(String, String)>,
    RawQuery(raw): RawQuery,
    query: Result<Query<RunnerDurableTaskFilesQuery>, QueryRejection>,
) -> Result<Response, Refusal> {
    let (run_id, task_id, input) = parse_query(&run, &task, raw.as_deref(), query)?;
    let ceiling = services.pages().list;
    let limit = match input.limit {
        None => ceiling.default_rows(),
        Some(n) if (1..=ceiling.max()).contains(&n) => n,
        Some(_) => {
            return Err(Refusal::malformed_sentence(
                afd_http::paging::limit_sentence("Task file page limit must be", ceiling),
            ));
        }
    };
    let caller = CheckpointFileCaller::Run(DurableTaskRun {
        runner_id: runner.id(),
        run_id: &run_id,
        fencing_token: input.fencing_token,
    });
    let listed = services
        .tasks()
        .list_checkpoint_files(caller, &task_id, input.starting_after.as_deref(), limit)
        .await
        .map_err(Refusal::conflict_or_at(EVENT, conflict))?;
    Ok((
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(listed),
    )
        .into_response())
}

#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_DURABLE_TASK_FILE_DOWNLOAD,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_durable_task_file_download",
    summary = "Download one workspace file from a same-fleet durable task checkpoint",
    description = "Requires an active fenced run on the same fleet. Decrypts and streams the requested regular file without exposing checkpoint keys or bucket URLs.",
    params(
        ("run_id" = String, Path, description = "Active run UUIDv7."),
        ("durable_task_id" = String, Path, description = "Same-fleet durable task UUIDv7."),
        RunnerDurableTaskFileDownloadQuery,
    ),
    responses(
        (status = 200, description = "Verified file bytes", body = String, content_type = "application/octet-stream"),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 503, description = "Checkpoint storage unavailable"),
        afd_http::openapi::GuardedFailures,
    )
))]
pub(crate) async fn download<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run, task)): Path<(String, String)>,
    RawQuery(raw): RawQuery,
    query: Result<Query<RunnerDurableTaskFileDownloadQuery>, QueryRejection>,
) -> Result<Response, Refusal> {
    let (run_id, task_id, input) = parse_query(&run, &task, raw.as_deref(), query)?;
    let caller = CheckpointFileCaller::Run(DurableTaskRun {
        runner_id: runner.id(),
        run_id: &run_id,
        fencing_token: input.fencing_token,
    });
    let reader = services
        .tasks()
        .open_checkpoint_file(caller, &task_id, &input.path)
        .await
        .map_err(Refusal::conflict_or_at(EVENT, conflict))?;
    let size = reader.size;
    let stream = reader
        .stream(0, size)
        .await
        .map_err(Refusal::conflict_or_at(EVENT, conflict))?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

fn parse_query<T: garde::Validate<Context = ()>>(
    run: &str,
    task: &str,
    raw: Option<&str>,
    query: Result<Query<T>, QueryRejection>,
) -> Result<(Uuid7, Uuid7, garde::Valid<T>), Refusal> {
    let run_id = parse_id(run, DETAIL_RUN_ID)?;
    let task_id = parse_id(task, DETAIL_DURABLE_TASK_ID)?;
    validate_raw_query(raw.unwrap_or_default())?;
    let Query(value) = query.map_err(|_invalid| Refusal::malformed(MALFORMED))?;
    let input = garde::Unvalidated::new(value)
        .validate()
        .map_err(|report| Refusal::malformed(SENTENCES.pick(&report)))?;
    Ok((run_id, task_id, input))
}

fn validate_raw_query(raw: &str) -> Result<(), Refusal> {
    for pair in raw.split('&').filter(|part| !part.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let decoded_key = decode_form(key).map_err(|_invalid| Refusal::malformed(MALFORMED))?;
        let detail = match decoded_key.as_ref() {
            "starting_after" => DETAIL_CURSOR,
            "path" => DETAIL_PATH,
            _ => MALFORMED,
        };
        let _decoded_value = decode_form(value).map_err(|_invalid| Refusal::malformed(detail))?;
    }
    Ok(())
}

fn conflict(error: &afd_fleet::Error) -> Option<&'static str> {
    match error.code() {
        af_core::error_code::RUN_STALE_FENCING_TOKEN => Some("superseded"),
        af_core::error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE => Some("incompatible"),
        _ => None,
    }
}
