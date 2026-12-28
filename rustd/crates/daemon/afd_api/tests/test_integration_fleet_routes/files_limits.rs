//! Multipart ceiling, framing, storage-availability, and workspace-isolation route tests.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::{error_code, id::Uuid7};
use axum::body::{Body, Bytes};
use futures_util::{StreamExt as _, stream};
use http::{Method, Request, StatusCode, header};
use serde_json::json;
use tower::ServiceExt as _;

use super::files::{TINY_PNG, msg_multipart, new_fleet_id, upload_row_count};
use super::fixture::Fixture;
use super::seed::{BOUNDARY, build_multipart};
use super::{json_body, mint, send};

#[tokio::test]
async fn a_valid_single_chunk_upload_over_64_kib_succeeds() {
    let f = Fixture::create().await;
    let (router, objects) = f.router_with_uploads().await;
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );
    let payload = vec![b'a'; 128 * 1024];
    let res = Fixture::send_multipart(
        &router,
        &url,
        &f.token,
        BOUNDARY,
        msg_multipart(&mint(), "", "notes.txt", &payload),
    )
    .await;
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    assert_eq!(upload_row_count(&f).await, 1);
    assert_eq!(objects.lock().expect("objs").len(), 1);
    f.cleanup().await;
}

#[tokio::test]
async fn a_file_over_the_ceiling_is_refused_413_and_admits_no_turn() {
    let f = Fixture::create().await;
    let (router, _) = f.router_with_uploads().await;
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );
    let oversize = vec![b'z'; 20 * 1024 * 1024 + 1];
    let res = Fixture::send_multipart(
        &router,
        &url,
        &f.token,
        BOUNDARY,
        msg_multipart(&mint(), "", "huge.bin", &oversize),
    )
    .await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body = json_body(res).await;
    assert_eq!(body["error_code"], error_code::PAYLOAD_TOO_LARGE.as_str());
    assert_eq!(body["detail"], "Uploaded file exceeds the 20 MiB limit");
    assert_eq!(upload_row_count(&f).await, 0);
    f.cleanup().await;
}

#[tokio::test]
async fn files_without_storage_answer_503_and_text_still_works() {
    let f = Fixture::create().await;
    let router = f.router();
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );

    let refused = Fixture::send_multipart(
        &router,
        &url,
        &f.token,
        BOUNDARY,
        msg_multipart(&mint(), "", "a.png", TINY_PNG),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json_body(refused).await["error_code"],
        error_code::UPLOAD_STORAGE_UNAVAILABLE.as_str()
    );

    let text_ok = send(
        &router,
        Method::POST,
        &url,
        Some(&f.token),
        r#"{"message":"plain text"}"#,
    )
    .await;
    assert_eq!(text_ok.status(), StatusCode::ACCEPTED);
    f.cleanup().await;
}

#[tokio::test]
async fn a_multipart_body_without_a_leading_request_part_is_refused() {
    let f = Fixture::create().await;
    let (router, _) = f.router_with_uploads().await;
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );
    let ok = json!({"message":"","operation_id":mint()}).to_string();
    let img = ("file", Some("a.png"), Some("image/png"), TINY_PNG);
    let cases = [
        build_multipart(&[
            img,
            ("request", None, Some("application/json"), ok.as_bytes()),
        ]),
        build_multipart(&[
            (
                "request",
                None,
                Some("application/json"),
                br#"{"message":"hi"}"#,
            ),
            img,
        ]),
        build_multipart(&[
            (
                "request",
                None,
                Some("application/json"),
                br#"{"message":"hi","operation_id":"bad"}"#,
            ),
            img,
        ]),
    ];
    for body in cases {
        let resp = Fixture::send_multipart(&router, &url, &f.token, BOUNDARY, body).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            json_body(resp).await["error_code"],
            error_code::INVALID_REQUEST.as_str()
        );
    }
    assert_eq!(upload_row_count(&f).await, 0);
    f.cleanup().await;
}

#[tokio::test]
async fn a_file_sent_to_another_workspaces_fleet_is_refused_before_it_is_read() {
    let f = Fixture::create().await;
    let other = Fixture::create().await;
    let (router, _) = f.router_with_uploads().await;
    let (other_router, _) = other.router_with_uploads().await;
    let other_fleet = new_fleet_id(&other, &other_router, &other.token).await;

    let bytes_read = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&bytes_read);
    let raw = msg_multipart(&mint(), "", "x.png", TINY_PNG);
    let body = Body::from_stream(stream::iter(vec![Bytes::from(raw)]).map(move |chunk| {
        counter.fetch_add(chunk.len(), Ordering::SeqCst);
        Ok::<Bytes, Infallible>(chunk)
    }));
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("{}/messages", f.fleet(&other_fleet)))
        .header(header::AUTHORIZATION, format!("Bearer {}", f.token))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(body)
        .expect("request");
    let resp = router.oneshot(req).await.expect("response");
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        bytes_read.load(Ordering::SeqCst),
        0,
        "foreign workspace fleet must be refused before reading body bytes"
    );
    assert_eq!(upload_row_count(&f).await, 0);
    assert_eq!(upload_row_count(&other).await, 0);
    other.cleanup().await;
    f.cleanup().await;
}

#[tokio::test]
async fn multipart_steer_covers_replay_conflict_and_malformed_request() {
    let f = Fixture::create().await;
    let (router, _) = f.router_with_uploads().await;
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );
    let op = mint();
    let first = msg_multipart(&op, "hi", "a.png", TINY_PNG);
    assert_eq!(
        Fixture::send_multipart(&router, &url, &f.token, BOUNDARY, first)
            .await
            .status(),
        StatusCode::ACCEPTED
    );
    let conflict = msg_multipart(&op, "hi", "a.png", b"different");
    let resp = Fixture::send_multipart(&router, &url, &f.token, BOUNDARY, conflict).await;
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_body(resp).await["error_code"],
        error_code::AGENTSFLEET_OPERATION_CONFLICT.as_str()
    );
    let bad_json = build_multipart(&[("request", None, Some("application/json"), b"{bad")]);
    assert_eq!(
        Fixture::send_multipart(&router, &url, &f.token, BOUNDARY, bad_json)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    f.cleanup().await;
}

#[tokio::test]
async fn addressed_multipart_replay_after_archive_never_stores_extra_files() {
    let f = Fixture::create().await;
    let (router, objects) = f.router_with_uploads().await;
    let source = new_fleet_id(&f, &router, &f.token).await;
    let target = new_fleet_id(&f, &router, &f.token).await;
    let url = format!("{}/messages", f.fleet(&target));
    let req =
        json!({"message":"check", "operation_id":mint(), "reply_to_fleet_id":source}).to_string();
    let request = ("request", None, Some("application/json"), req.as_bytes());
    let file = ("file", Some("a.png"), Some("image/png"), TINY_PNG);
    let send_parts = |body| Fixture::send_multipart(&router, &url, &f.token, BOUNDARY, body);
    let first = send_parts(build_multipart(&[request, file])).await;
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let accepted = json_body(first).await;

    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(Uuid7::parse(&source).expect("source id"))
        .execute(&mut *f.db.acquire().await.expect("connection"))
        .await
        .expect("archive source");

    let retry = send_parts(build_multipart(&[request, file])).await;
    assert_eq!(retry.status(), StatusCode::ACCEPTED);
    let replay = json_body(retry).await;
    assert_eq!(replay["turn_id"], accepted["turn_id"]);
    assert_eq!(replay["replayed"], true);
    let extra = send_parts(build_multipart(&[request, file, file])).await;
    assert_eq!(extra.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_body(extra).await["error_code"],
        error_code::AGENTSFLEET_OPERATION_CONFLICT.as_str()
    );
    assert_eq!(upload_row_count(&f).await, 1);
    assert_eq!(objects.lock().expect("objects").len(), 1);
    f.cleanup().await;
}

fn create_png_multipart(model: &Uuid7, op: &str) -> Vec<u8> {
    let req = json!({"message": "", "operation_id": op, "model_ref": model}).to_string();
    build_multipart(&[
        ("request", None, Some("application/json"), req.as_bytes()),
        ("file", Some("a.png"), Some("image/png"), TINY_PNG),
    ])
}

#[tokio::test]
async fn multipart_create_and_steer_refuse_unreachable_bucket_without_residual_state() {
    let f = Fixture::create().await;
    let router = f.router_with_unreachable_uploads().await;
    let body = create_png_multipart(&f.model, mint().as_str());
    let create_down = Fixture::send_multipart(&router, &f.fleets(), &f.token, BOUNDARY, body).await;
    assert_eq!(create_down.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json_body(create_down).await["error_code"],
        error_code::UPLOAD_STORAGE_UNAVAILABLE.as_str()
    );

    let fleet_id = new_fleet_id(&f, &router, &f.token).await;
    let steer_url = format!("{}/messages", f.fleet(&fleet_id));
    let steer_body = msg_multipart(&mint(), "", "b.png", TINY_PNG);
    let steer_down =
        Fixture::send_multipart(&router, &steer_url, &f.token, BOUNDARY, steer_body).await;
    assert_eq!(steer_down.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json_body(steer_down).await["error_code"],
        error_code::UPLOAD_STORAGE_UNAVAILABLE.as_str()
    );
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fleet.uploads WHERE workspace_id = $1 AND stored_at IS NOT NULL",
    )
    .bind(&f.workspace)
    .fetch_one(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("stored uploads");
    assert_eq!(stored, 0);
    let msgs = send(&router, Method::GET, &steer_url, Some(&f.token), "").await;
    let items = json_body(msgs).await;
    assert_eq!(items["items"].as_array().expect("items").len(), 1);
    f.cleanup().await;
}
