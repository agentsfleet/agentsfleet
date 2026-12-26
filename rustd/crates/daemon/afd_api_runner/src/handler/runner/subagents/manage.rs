//! `GET/DELETE /v1/runners/me/runs/{run_id}/subagents[/{child_id}]` — list or
//! recursively cancel subagent lanes in the held conversation tree.

use std::borrow::Cow;
use std::sync::Arc;

#[cfg(feature = "openapi")]
use af_wire::subagent_verb::SubagentKillResponse;
use af_wire::subagent_verb::SubagentListResponse;
use afd_http::handler::{Refusal, parse_id};
use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::response::{IntoResponse as _, Response};

use super::{DETAIL_CHILD_ID, EVENT_FAILED, kill_response, summary_of};
use crate::auth::RunnerIdentity;
use crate::handler::runner::schedule::{fence, standing, write_fence};
use crate::services::{RunPlane as _, RunnerPlane};

/// Lists subagent lanes in the held run's conversation tree.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = af_wire::paths::RUN_SUBAGENTS,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_list_subagents",
    summary = "List subagent lanes in the running conversation tree",
    description = concat!(
        "Lists the subagent lanes of the conversation the run belongs to, newest first. ",
        "Continue with `starting_after` and `limit`.",
    ),
    params(
        afd_http::openapi::path::Run,
        afd_http::openapi::query::Fence,
        ("starting_after" = Option<String>, Query, description = "Use the previous response's `next_cursor` unchanged."),
        ("limit" = Option<u32>, Query, description = "Page size, 1 to 100. Defaults to 50."),
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = SubagentListResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let query = query.unwrap_or_default();
    let token = fence(Some(&query))?;
    let walk = afd_http::paging::walk(&query, services.pages().list)?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let page = services
        .runs()
        .list_tree_subagents(&run, &walk)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    let next_cursor = page.next_cursor().map(Cow::Owned);
    Ok(Json(SubagentListResponse {
        items: page.rows.into_iter().map(summary_of).collect(),
        total: None,
        next_cursor,
    })
    .into_response())
}

/// Recursively cancels one subagent lane and all its descendants.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = af_wire::paths::RUN_SUBAGENT,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_kill_subagent",
    summary = "Recursively cancel a subagent lane and its descendants",
    params(afd_http::openapi::path::RunSubagent, afd_http::openapi::query::Fence),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = SubagentKillResponse),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn kill_one<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path((run_id, child_id)): Path<(String, String)>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let token = fence(query.as_deref())?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let child = parse_id(&child_id, DETAIL_CHILD_ID)?;
    let guard = write_fence(runner.id(), &run_id, token)?;
    let outcome = services
        .runs()
        .kill_subagents(&run, &[child], &guard)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    Ok(Json(kill_response(outcome)).into_response())
}

/// Recursively cancels all descendant subagent lanes beneath the held run.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = af_wire::paths::RUN_SUBAGENTS,
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "runner_kill_all_subagents",
    summary = "Recursively cancel all descendant subagent lanes",
    params(afd_http::openapi::path::Run, afd_http::openapi::query::Fence),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = SubagentKillResponse),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn kill_all<D: RunnerPlane>(
    State(services): State<Arc<D>>,
    RunnerIdentity(runner): RunnerIdentity,
    Path(run_id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, Refusal> {
    let token = fence(query.as_deref())?;
    let run = standing(&*services, runner.id(), &run_id, token).await?;
    let guard = write_fence(runner.id(), &run_id, token)?;
    let outcome = services
        .runs()
        .kill_all_subagents(&run, &guard)
        .await
        .map_err(Refusal::at(EVENT_FAILED))?;
    Ok(Json(kill_response(outcome)).into_response())
}
