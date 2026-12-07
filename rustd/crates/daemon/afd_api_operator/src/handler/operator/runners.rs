//! Runner list and detail HTTP adapters.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use afd_api_wire::operator::{RunnerDetail, RunnerItem, RunnersResponse};
use afd_runner::{RunnerDetail as StoredDetail, RunnerItem as StoredItem, RunnerScope};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse as _, Response};

use super::query;
use crate::OperatorPlane;
use crate::handler::{parse_id, refuse};

const EVENT_LIST: &str = "runner_list_failed";
const EVENT_DETAIL: &str = "runner_detail_failed";

#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/admin/runners",
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "list_platform_runners",
    summary = "List platform runners",
    description = concat!(
        "Lists every runner newest first, tenant runners included with their `tenant_id`. ",
        "Requires platform administrator access. Each item ",
        "includes its current connection status, without authentication state or token ",
        "hashes. Use `next_cursor` to continue.",
    ),
    params(
        afd_http::openapi::query::OperatorPage,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = RunnersResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: OperatorPlane>(
    State(services): State<Arc<D>>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    page(
        services.runners().platform(),
        &params,
        services.pages().list,
    )
    .await
}

/// One page of the runners `scope` covers, newest first.
pub(super) async fn page(
    scope: RunnerScope<'_>,
    params: &HashMap<String, String>,
    ceiling: af_validate::Ceiling,
) -> Response {
    let page = match query::page(params, ceiling) {
        Ok(page) => page,
        Err(bad) => {
            return afd_http::handler::Refusal::malformed_sentence(
                bad.sentence(ceiling).into_owned(),
            )
            .into_response();
        }
    };
    match scope.list_runners(page.cursor.as_ref(), page.limit).await {
        Ok(rows) => Json(RunnersResponse {
            items: rows.items().iter().map(item).collect(),
            total: rows.total(),
            next_cursor: rows
                .next_cursor()
                .map(|cursor| Cow::Owned(query::format(cursor))),
        })
        .into_response(),
        Err(error) => refuse(&error, EVENT_LIST),
    }
}

#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/admin/runners/{runner_id}",
    tag = afd_http::openapi::tag::RUNNERS,
    operation_id = "get_platform_runner",
    summary = "Read a platform runner",
    description = concat!(
        "Returns a runner's details and current work. Requires platform administrator ",
        "access.",
    ),
    params(
        afd_http::openapi::path::Runner,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = RunnerDetail<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn detail<D: OperatorPlane>(
    State(services): State<Arc<D>>,
    Path(raw): Path<String>,
) -> Response {
    read(services.runners().platform(), &raw).await
}

/// One runner within `scope`; a runner outside it is not found.
pub(super) async fn read(scope: RunnerScope<'_>, raw: &str) -> Response {
    let runner = match parse_id(raw, query::DETAIL_BAD_RUNNER_ID) {
        Ok(runner) => runner,
        Err(refused) => return refused.into_response(),
    };
    match scope.runner_detail(&runner).await {
        Ok(row) => Json(detail_payload(&row)).into_response(),
        Err(error) => refuse(&error, EVENT_DETAIL),
    }
}

fn item(row: &StoredItem) -> RunnerItem<'static> {
    RunnerItem {
        cordon: row.cordon().copied(),
        id: Cow::Owned(row.id().to_string()),
        tenant_id: row.tenant_id().map(|tenant| Cow::Owned(tenant.to_string())),
        host_id: Cow::Owned(row.host_id().to_owned()),
        sandbox_tier: Cow::Owned(row.sandbox_tier().to_owned()),
        status: row.status(),
        liveness: row.liveness(),
        labels: row.labels().iter().cloned().map(Cow::Owned).collect(),
        last_seen_at: row.last_seen_at(),
        created_at: row.created_at(),
        assigned_policy: row.assigned_policy().clone(),
        achievable: row.achievable().cloned(),
        degraded: row.is_degraded(),
        degraded_reason: row
            .degraded_reason()
            .map(|reason| Cow::Owned(reason.to_owned())),
        host: row.host(),
    }
}

fn detail_payload(row: &StoredDetail) -> RunnerDetail<'static> {
    RunnerDetail {
        item: item(row.item()),
        active_run_count: row.active_run_count(),
        active_fleet_count: row.active_fleet_count(),
        selftest_requested_at: row.selftest_requested_at(),
        selftest_completed_at: row.selftest_completed_at(),
        selftest: row.selftest().cloned(),
        healthy_before_uncordon_seconds: row.healthy_before_uncordon_seconds(),
    }
}
