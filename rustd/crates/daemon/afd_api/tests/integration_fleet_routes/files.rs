//! Multipart message and fleet-creation routes over the full HTTP router and live Postgres.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::{error_code, id::Uuid7};
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Barrier;

use super::fixture::{Fixture, SESSION};
use super::seed::{BOUNDARY, build_multipart};
use super::{json_body, mint, seed, send};

pub(super) const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

pub(super) fn msg_multipart(op: &Uuid7, text: &str, filename: &str, data: &[u8]) -> Vec<u8> {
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

pub(super) async fn new_fleet_id(f: &Fixture, router: &Router, token: &str) -> String {
    f.create_fleet(router, token).await["fleet"]["id"]
        .as_str()
        .expect("fleet id")
        .to_owned()
}

pub(super) async fn upload_row_count(f: &Fixture) -> i64 {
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

#[tokio::test]
async fn multipart_fleet_creation_handles_zero_files_and_unconfigured_storage() {
    let f = Fixture::create().await;
    let (router, _) = f.router_with_uploads().await;
    let empty = json!({"message":"","operation_id":mint()}).to_string();
    let empty_mp =
        build_multipart(&[("request", None, Some("application/json"), empty.as_bytes())]);
    let empty_res =
        Fixture::send_multipart(&router, &f.fleets(), &f.token, BOUNDARY, empty_mp).await;
    assert_eq!(empty_res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        json_body(empty_res).await["error_code"],
        error_code::INVALID_REQUEST.as_str()
    );
    let text = json!({"message":"hi","operation_id":mint(),"model_ref":f.model}).to_string();
    let text_mp = build_multipart(&[("request", None, Some("application/json"), text.as_bytes())]);
    assert_eq!(
        Fixture::send_multipart(&router, &f.fleets(), &f.token, BOUNDARY, text_mp)
            .await
            .status(),
        StatusCode::CREATED
    );
    let no_storage = f.router();
    let req = json!({"message":"","operation_id":mint()}).to_string();
    let unavail = build_multipart(&[
        ("request", None, Some("application/json"), req.as_bytes()),
        ("file", Some("a.png"), Some("image/png"), TINY_PNG),
    ]);
    let unavail_res =
        Fixture::send_multipart(&no_storage, &f.fleets(), &f.token, BOUNDARY, unavail).await;
    assert_eq!(unavail_res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json_body(unavail_res).await["error_code"],
        error_code::UPLOAD_STORAGE_UNAVAILABLE.as_str()
    );
    f.cleanup().await;
}

#[tokio::test]
async fn multipart_fleet_creation_stores_multiple_files_and_rejects_replay_conflict() {
    let f = Fixture::create().await;
    let (router, objects) = f.router_with_uploads().await;
    let req = json!({"message":"","operation_id":mint(),"model_ref":f.model}).to_string();
    let two_mp = build_multipart(&[
        ("request", None, Some("application/json"), req.as_bytes()),
        ("file", Some("a.png"), Some("image/png"), TINY_PNG),
        ("file", Some("b.txt"), Some("text/plain"), b"hello"),
    ]);
    assert_eq!(
        Fixture::send_multipart(&router, &f.fleets(), &f.token, BOUNDARY, two_mp)
            .await
            .status(),
        StatusCode::CREATED
    );
    assert_eq!(objects.lock().expect("objs").len(), 2);
    let conflict_mp = build_multipart(&[
        ("request", None, Some("application/json"), req.as_bytes()),
        ("file", Some("a.png"), Some("image/png"), b"changed"),
    ]);
    let conflict =
        Fixture::send_multipart(&router, &f.fleets(), &f.token, BOUNDARY, conflict_mp).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_body(conflict).await["error_code"],
        error_code::FLEET_REPLAY.as_str()
    );
    f.cleanup().await;
}

#[tokio::test]
async fn a_download_requires_current_access_turn_membership_and_intact_bytes() {
    let f = Fixture::create().await;
    let (router, objects) = f.router_with_uploads().await;
    let fleet = new_fleet_id(&f, &router, &f.token).await;
    let base = f.fleet(&fleet);
    let posted = Fixture::send_multipart(
        &router,
        &format!("{base}/messages"),
        &f.token,
        BOUNDARY,
        msg_multipart(&mint(), "", "shot.png", TINY_PNG),
    )
    .await;
    assert_eq!(posted.status(), StatusCode::ACCEPTED);
    let receipt = json_body(posted).await;
    let turn = receipt["turn_id"].as_str().expect("turn id");
    let thread = json_body(
        send(
            &router,
            Method::GET,
            &format!("{base}/messages"),
            Some(&f.token),
            "",
        )
        .await,
    )
    .await;
    let turns = thread["items"].as_array().expect("thread");
    let item = turns
        .iter()
        .find(|row| row["turn_id"] == turn)
        .expect("file turn");
    let upload = item["uploads"][0]["id"].as_str().expect("upload id");
    let other = turns
        .iter()
        .find(|row| row["turn_id"] != turn)
        .expect("initial turn")["turn_id"]
        .as_str()
        .expect("other turn");
    let path = format!("{base}/turns/{turn}/uploads/{upload}/download");
    assert_eq!(
        send(&f.router(), Method::GET, &path, Some(&f.token), "")
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    let saved = send(&router, Method::GET, &path, Some(&f.token), "").await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(saved.headers()["cache-control"], "private, no-store");
    assert_eq!(saved.headers()["x-content-type-options"], "nosniff");
    assert!(
        saved.headers()["content-disposition"]
            .to_str()
            .expect("disposition")
            .ends_with("shot.png")
    );
    let body = axum::body::to_bytes(saved.into_body(), TINY_PNG.len())
        .await
        .expect("download");
    assert_eq!(body.as_ref(), TINY_PNG);
    assert_eq!(
        send(&router, Method::GET, &path, None, "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let denied = f.services(&[]).router();
    assert_eq!(
        send(&denied, Method::GET, &path, Some(&f.token), "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let other_fleet = new_fleet_id(&f, &router, &f.token).await;
    for wrong in [
        path.replace(turn, other),
        path.replace(&fleet, &other_fleet),
        path.replace(upload, mint().as_str()),
    ] {
        assert_eq!(
            send(&router, Method::GET, &wrong, Some(&f.token), "")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    for bytes in objects.lock().expect("bucket").values_mut() {
        bytes.fill(0);
    }
    assert_eq!(
        send(&router, Method::GET, &path, Some(&f.token), "")
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    f.cleanup().await;
}
