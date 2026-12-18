//! Multipart message and fleet-creation routes over the full HTTP router and live Postgres.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::{error_code, id::Uuid7};
use axum::Router;
use axum::body::{Body, Bytes};
use futures_util::{StreamExt as _, stream};
use http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use tokio::sync::Barrier;
use tower::ServiceExt as _;

use super::fixture::{Fixture, SESSION};
use super::seed::{BOUNDARY, build_multipart};
use super::{json_body, mint, seed, send};

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn msg_multipart(op: &Uuid7, text: &str, filename: &str, data: &[u8]) -> Vec<u8> {
    let req = json!({ "message": text, "operation_id": op }).to_string();
    build_multipart(&[
        ("request", None, Some("application/json"), req.as_bytes()),
        (
            "file",
            Some(filename),
            Some("application/octet-stream"),
            data,
        ),
    ])
}

async fn new_fleet_id(f: &Fixture, router: &Router, token: &str) -> String {
    f.create_fleet(router, token).await["fleet"]["id"]
        .as_str()
        .expect("fleet id")
        .to_owned()
}

async fn upload_row_count(f: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM fleet.uploads WHERE workspace_id = $1")
        .bind(&f.workspace)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("count uploads")
}

async fn assert_turn_carries_png(f: &Fixture, router: &Router, fleet: &str, turn_id: &str) {
    let thread = send(
        router,
        Method::GET,
        &format!("{}/messages", f.fleet(fleet)),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(thread.status(), StatusCode::OK);
    let thread_json = json_body(thread).await;
    let item = thread_json["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["turn_id"] == turn_id)
        .expect("file turn");
    assert_eq!(item["uploads"][0]["name"], "shot.png");
    assert_eq!(item["uploads"][0]["media_type"], "image/png");
    assert_eq!(item["uploads"][0]["size_bytes"], TINY_PNG.len());

    let turn_uuid = Uuid7::parse(turn_id).expect("turn uuid");
    sqlx::query("UPDATE loops.active_turns SET opened_at = now() WHERE id = $1")
        .bind(&turn_uuid)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("open turn");

    let detail = send(
        router,
        Method::GET,
        &format!("{}/turns/{turn_id}", f.fleet(fleet)),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(detail.status(), StatusCode::OK);
    assert_eq!(json_body(detail).await["uploads"][0]["name"], "shot.png");

    let stopped = send(
        router,
        Method::PATCH,
        &format!("{}/turns/{turn_id}", f.fleet(fleet)),
        Some(&f.token),
        r#"{"status":"cancelled"}"#,
    )
    .await;
    assert_eq!(stopped.status(), StatusCode::OK);
    assert_eq!(json_body(stopped).await["uploads"][0]["name"], "shot.png");
}

#[tokio::test]
async fn a_message_of_one_file_and_no_text_is_admitted() {
    let f = Fixture::create().await;
    let (router, _objects) = f.router_with_uploads().await;
    let fleet = new_fleet_id(&f, &router, &f.token).await;
    let body = msg_multipart(&mint(), "", "shot.png", TINY_PNG);
    let posted = Fixture::send_multipart(
        &router,
        &format!("{}/messages", f.fleet(&fleet)),
        &f.token,
        BOUNDARY,
        body,
    )
    .await;
    assert_eq!(posted.status(), StatusCode::ACCEPTED);
    let turn_id = json_body(posted).await["turn_id"]
        .as_str()
        .expect("turn_id")
        .to_owned();
    assert_turn_carries_png(&f, &router, &fleet, &turn_id).await;
    f.cleanup().await;
}

#[tokio::test]
async fn a_message_with_neither_text_nor_a_file_is_refused() {
    let f = Fixture::create().await;
    let (router, _) = f.router_with_uploads().await;
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );

    let json_empty = send(
        &router,
        Method::POST,
        &url,
        Some(&f.token),
        r#"{"message":""}"#,
    )
    .await;
    assert_eq!(json_empty.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        json_body(json_empty).await["error_code"],
        error_code::INVALID_REQUEST.as_str()
    );

    let req = json!({"message": "", "operation_id": mint()}).to_string();
    let mp_empty = build_multipart(&[("request", None, Some("application/json"), req.as_bytes())]);
    let mp_res = Fixture::send_multipart(&router, &url, &f.token, BOUNDARY, mp_empty).await;
    assert_eq!(mp_res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        json_body(mp_res).await["error_code"],
        error_code::INVALID_REQUEST.as_str()
    );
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
    assert_eq!(
        json_body(res).await["error_code"],
        error_code::PAYLOAD_TOO_LARGE.as_str()
    );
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

#[tokio::test(flavor = "multi_thread")]
async fn a_hundred_repeats_of_one_send_admit_one_turn() {
    let f = Fixture::create().await;
    let (router, objects) = f.router_with_uploads().await;
    let url = format!(
        "{}/messages",
        f.fleet(&new_fleet_id(&f, &router, &f.token).await)
    );
    let body = Arc::new(msg_multipart(&mint(), "same send", "doc.png", TINY_PNG));
    let barrier = Arc::new(Barrier::new(100));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));

    let handles: Vec<_> = (0..100)
        .map(|_| {
            let (router, url, token, body, b, active, max_active) = (
                router.clone(),
                url.clone(),
                f.token.clone(),
                Arc::clone(&body),
                Arc::clone(&barrier),
                Arc::clone(&in_flight),
                Arc::clone(&peak),
            );
            tokio::spawn(async move {
                b.wait().await;
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                max_active.fetch_max(now, Ordering::SeqCst);
                let resp =
                    Fixture::send_multipart(&router, &url, &token, BOUNDARY, (*body).clone()).await;
                active.fetch_sub(1, Ordering::SeqCst);
                assert_eq!(resp.status(), StatusCode::ACCEPTED);
                json_body(resp).await
            })
        })
        .collect();
    let mut replies: Vec<Value> = Vec::with_capacity(100);
    for h in handles {
        replies.push(h.await.expect("task ok"));
    }
    assert!(peak.load(Ordering::SeqCst) > 1, "expected concurrent sends");
    let first_turn = replies[0]["turn_id"].as_str().expect("turn_id");
    assert!(replies.iter().all(|r| r["turn_id"] == first_turn));
    assert_eq!(replies.iter().filter(|r| r["replayed"] == true).count(), 99);
    assert_eq!(upload_row_count(&f).await, 1);
    assert_eq!(objects.lock().expect("objs").len(), 1);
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
async fn a_turn_with_files_is_not_folded_into_a_running_turn() {
    let mut f = Fixture::create().await;
    let (chat_model, _name) = f.chat_model().await;
    let router = f.signed_in_with_uploads(f.owner.as_str()).await;
    let fleet_json = f.create_fleet(&router, SESSION).await;
    let fleet = Uuid7::parse(fleet_json["fleet"]["id"].as_str().expect("fleet")).expect("uuid");
    let turn =
        Uuid7::parse(fleet_json["accepted"]["turn_id"].as_str().expect("turn")).expect("uuid");
    seed::live_run(&f, &fleet, &turn).await;

    let msg_url = format!("{}/messages", f.fleet(fleet.as_str()));
    let body = msg_multipart(&mint(), "look at this", "chart.png", TINY_PNG);
    let sent = Fixture::send_multipart(&router, &msg_url, SESSION, BOUNDARY, body).await;
    assert_eq!(sent.status(), StatusCode::ACCEPTED);
    assert_eq!(json_body(sent).await["disposition"], "queued");

    let req = json!({"message":"","operation_id":mint(),"model_ref":chat_model}).to_string();
    let mp = build_multipart(&[
        ("request", None, Some("application/json"), req.as_bytes()),
        ("file", Some("first.png"), Some("image/png"), TINY_PNG),
    ]);
    let created = Fixture::send_multipart(&router, &f.fleets(), SESSION, BOUNDARY, mp).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    f.cleanup().await;
}
