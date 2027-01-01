//! End-to-end HTTP integration tests for tenant-plane and runner-plane
//! durable-task checkpoint file listing, pagination, streaming downloads, and refusals.

mod r2;
mod refusals;
mod seed;
mod upload;

use futures_util::TryStreamExt as _;
use http::{Method, StatusCode, header};
use serde_json::{Value, json};

use super::problem;
use crate::harness::{json_body, send, send_with_headers};
use refusals::{verify_http_refusals, verify_incompatible_conflicts};
use seed::LiveCheckpointHttp;

async fn body_bytes(response: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response bytes")
        .to_vec()
}

#[tokio::test]
async fn durable_task_checkpoint_files_list_paginate_stream_and_refuse_over_http() {
    let mut env = LiveCheckpointHttp::create().await;
    verify_before_commit(&env).await;
    env.commit_sample_checkpoint().await;
    verify_paginated_lists(&env).await;
    verify_incremental_streaming(&env).await;
    verify_tenant_downloads(&env).await;
    verify_runner_downloads(&env).await;
    verify_http_refusals(&env).await;
    verify_incompatible_conflicts(&env).await;
    Box::pin(env.finish()).await;
}

async fn verify_before_commit(env: &LiveCheckpointHttp) {
    let t_list = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files(""),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_eq!(t_list.status(), StatusCode::OK);
    assert_header(&t_list, &header::CACHE_CONTROL, "private, no-store");
    let body = json_body(t_list).await;
    assert_eq!(
        body,
        json!({"items": [], "total": null, "next_cursor": null})
    );

    let r_list = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!("?fencing_token={}", env.fixture.run.fence)),
        Some(&env.fixture.runner.token),
        "",
    )
    .await;
    assert_eq!(r_list.status(), StatusCode::OK);
    assert_header(&r_list, &header::CACHE_CONTROL, "no-store");
    assert_eq!(
        json_body(r_list).await,
        json!({"items": [], "total": null, "next_cursor": null})
    );

    let t_dl = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=report.txt"),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_eq!(t_dl.status(), StatusCode::NOT_FOUND);
    problem(&json_body(t_dl).await, "UZ-DT-001");
}

async fn verify_paginated_lists(env: &LiveCheckpointHttp) {
    let tenant_items = walk_pages(env, false).await;
    let runner_items = walk_pages(env, true).await;
    assert_eq!(tenant_items, runner_items);
    let paths: Vec<&str> = tenant_items
        .iter()
        .filter_map(|v| v.pointer("/path").and_then(Value::as_str))
        .collect();
    assert_eq!(
        paths,
        vec!["dir", "dir/nested.txt", "empty.txt", "link", "report.txt"]
    );
    assert!(!paths.iter().any(|p| p.contains(&env.history_id)));
    assert_eq!(
        tenant_items.first().and_then(|v| v.pointer("/kind")),
        Some(&json!("directory"))
    );
    assert_eq!(
        tenant_items.get(1).and_then(|v| v.pointer("/kind")),
        Some(&json!("file"))
    );
    assert_eq!(
        tenant_items.get(1).and_then(|v| v.pointer("/size_bytes")),
        Some(&json!(18))
    );
    assert_eq!(
        tenant_items.get(3).and_then(|v| v.pointer("/kind")),
        Some(&json!("symlink"))
    );
    assert_eq!(
        tenant_items.get(3).and_then(|v| v.pointer("/target")),
        Some(&json!("dir/nested.txt"))
    );
}

async fn walk_pages(env: &LiveCheckpointHttp, runner: bool) -> Vec<Value> {
    let mut cursor: Option<String> = None;
    let mut items = Vec::new();
    let mut page_count = 0_usize;
    loop {
        let body = fetch_page(env, runner, cursor.as_deref()).await;
        assert_eq!(body.pointer("/total"), Some(&json!(5)));
        let page_items = body
            .pointer("/items")
            .and_then(Value::as_array)
            .expect("items array");
        assert!(page_items.len() <= 2);
        items.extend(page_items.iter().cloned());
        page_count += 1;
        cursor = body
            .pointer("/next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(page_count, 3);
    items
}

async fn fetch_page(env: &LiveCheckpointHttp, runner: bool, cursor: Option<&str>) -> Value {
    let (router, route, token) = if runner {
        let q = cursor.map_or_else(
            || format!("?fencing_token={}&limit=2", env.fixture.run.fence),
            |c| {
                format!(
                    "?fencing_token={}&limit=2&starting_after={c}",
                    env.fixture.run.fence
                )
            },
        );
        (
            env.runner_router(),
            env.runner_files(&q),
            &env.fixture.runner.token,
        )
    } else {
        let q = cursor.map_or_else(
            || "?limit=2".to_owned(),
            |c| format!("?limit=2&starting_after={c}"),
        );
        (&env.tenant_router, env.tenant_files(&q), &env.tenant_token)
    };
    let resp = send(router, Method::GET, &route, Some(token), "").await;
    assert_eq!(resp.status(), StatusCode::OK);
    json_body(resp).await
}

/// Proves chunk 1 streams over HTTP before chunk 2 is released from R2.
async fn verify_incremental_streaming(env: &LiveCheckpointHttp) {
    let release_chunk_two = env.r2.hold_get(&env.report_chunk_two_id);
    let response = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=report.txt"),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let first = stream
        .try_next()
        .await
        .expect("chunk 1 stream")
        .expect("chunk 1 bytes");
    assert_eq!(first.as_ref(), b"hello-");
    release_chunk_two.notify_one();
    let second = stream
        .try_next()
        .await
        .expect("chunk 2 stream")
        .expect("chunk 2 bytes");
    assert_eq!(second.as_ref(), b"world-2026");
    assert!(stream.try_next().await.expect("eof").is_none());
    env.r2.clear_gate();
}

async fn verify_tenant_downloads(env: &LiveCheckpointHttp) {
    let full = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=report.txt"),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_eq!(full.status(), StatusCode::OK);
    let disposition = full
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    assert!(
        disposition.contains("filename*=UTF-8''report.txt"),
        "{disposition}"
    );
    assert_header(&full, &header::CACHE_CONTROL, "private, no-store");
    assert_header(&full, &header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    assert_eq!(body_bytes(full).await, b"hello-world-2026");
    verify_tenant_ranges_and_empty(env).await;
}

async fn verify_tenant_ranges_and_empty(env: &LiveCheckpointHttp) {
    let ranged = send_with_headers(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=dir%2Fnested.txt"),
        Some(&env.tenant_token),
        "",
        &[(header::RANGE, "bytes=7-12")],
    )
    .await;
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_header(&ranged, &header::CONTENT_RANGE, "bytes 7-12/18");
    assert_eq!(body_bytes(ranged).await, b"packed");

    let oob = send_with_headers(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=dir%2Fnested.txt"),
        Some(&env.tenant_token),
        "",
        &[(header::RANGE, "bytes=99-120")],
    )
    .await;
    assert_eq!(oob.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    let empty = send(
        &env.tenant_router,
        Method::GET,
        &env.tenant_files("/download?path=empty.txt"),
        Some(&env.tenant_token),
        "",
    )
    .await;
    assert_eq!(empty.status(), StatusCode::OK);
    assert_eq!(body_bytes(empty).await.len(), 0);
}

async fn verify_runner_downloads(env: &LiveCheckpointHttp) {
    let fence = env.fixture.run.fence;
    let resp = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!("/download?fencing_token={fence}&path=report.txt")),
        Some(&env.fixture.runner.token),
        "",
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_header(&resp, &header::CONTENT_TYPE, "application/octet-stream");
    assert_header(&resp, &header::CACHE_CONTROL, "no-store");
    assert_header(&resp, &header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    assert_eq!(body_bytes(resp).await, b"hello-world-2026");

    let nested = send(
        env.runner_router(),
        Method::GET,
        &env.runner_files(&format!(
            "/download?fencing_token={fence}&path=dir%2Fnested.txt"
        )),
        Some(&env.fixture.runner.token),
        "",
    )
    .await;
    assert_eq!(nested.status(), StatusCode::OK);
    assert_eq!(body_bytes(nested).await, b"nested-packed-data");
}

fn assert_header(response: &axum::response::Response, name: &header::HeaderName, expected: &str) {
    assert_eq!(
        response.headers().get(name).and_then(|v| v.to_str().ok()),
        Some(expected),
        "header {name}"
    );
}
