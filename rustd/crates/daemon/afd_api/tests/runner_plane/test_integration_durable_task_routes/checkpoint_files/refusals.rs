//! HTTP refusal and incompatible-checkpoint conflict checks on both planes.

use af_core::id::Uuid7;
use afd_db::test_util::mint_id;
use http::{Method, StatusCode};
use serde_json::json;

use super::super::problem;
use super::seed::LiveCheckpointHttp;
use crate::harness::{json_body, send};

pub(super) async fn verify_http_refusals(env: &LiveCheckpointHttp) {
    verify_tenant_not_found(env).await;
    verify_runner_auth_and_fence(env).await;
}

async fn verify_tenant_not_found(env: &LiveCheckpointHttp) {
    for not_found in [
        env.tenant_files("/download?path=dir"),
        env.tenant_files("/download?path=link"),
        env.tenant_files("/download?path=missing.txt"),
        format!(
            "/v1/workspaces/{}/fleets/{}/durable_tasks/{}/files",
            env.fixture.owner.workspace,
            mint_id(),
            env.bound.task
        ),
    ] {
        let resp = send(
            &env.tenant_router,
            Method::GET,
            &not_found,
            Some(&env.tenant_token),
            "",
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{not_found}");
        problem(&json_body(resp).await, "UZ-DT-001");
    }
}

async fn verify_runner_auth_and_fence(env: &LiveCheckpointHttp) {
    let fence = env.fixture.run.fence;
    let unauth = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!("?fencing_token={fence}")),
        None,
        "",
    )
    .await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    problem(&json_body(unauth).await, "UZ-RUN-001");

    let foreign = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!("?fencing_token={fence}")),
        Some(&env.fixture.other.token),
        "",
    )
    .await;
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);
    problem(&json_body(foreign).await, "UZ-RUN-006");

    let stale = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!("?fencing_token={}", fence + 1)),
        Some(&env.fixture.runner.token),
        "",
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    let stale_body = json_body(stale).await;
    problem(&stale_body, "UZ-RUN-005");
    assert_eq!(
        stale_body.pointer("/current_state"),
        Some(&json!("superseded"))
    );
}

pub(super) async fn verify_incompatible_conflicts(env: &LiveCheckpointHttp) {
    verify_missing_object_download_conflicts(env).await;
    verify_incompatible_list_conflicts(env).await;
}

async fn verify_missing_object_download_conflicts(env: &LiveCheckpointHttp) {
    let key = env
        .r2
        .objects
        .lock()
        .expect("r2 lock")
        .keys()
        .find(|k| k.ends_with(&env.report_chunk_one_id))
        .expect("report chunk 1 key")
        .clone();
    env.r2.objects.lock().expect("r2 lock").remove(&key);

    let tenant = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=report.txt"),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_incompatible_conflict(tenant).await;

    let runner = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!(
            "/download?fencing_token={}&path=report.txt",
            env.fixture.run.fence
        )),
        Some(&env.fixture.runner.token),
        "",
    )
    .await;
    assert_incompatible_conflict(runner).await;
}

async fn verify_incompatible_list_conflicts(env: &LiveCheckpointHttp) {
    let mut conn = env.fixture.database.acquire().await.expect("db conn");
    sqlx::query(
        "UPDATE runner.checkpoints SET manifest = jsonb_set(manifest, '{format_version}', '99'::jsonb) WHERE id = $1",
    )
    .bind(Uuid7::parse(&env.checkpoint_id).expect("checkpoint id"))
    .execute(&mut *conn)
    .await
    .expect("bump format_version");
    drop(conn);

    let tenant_list = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files(""),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_incompatible_conflict(tenant_list).await;

    let runner_list = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!("?fencing_token={}", env.fixture.run.fence)),
        Some(&env.fixture.runner.token),
        "",
    )
    .await;
    assert_incompatible_conflict(runner_list).await;
}

async fn assert_incompatible_conflict(response: axum::response::Response) {
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = json_body(response).await;
    problem(&body, "UZ-DT-008");
    assert_eq!(body.pointer("/current_state"), Some(&json!("incompatible")));
}
