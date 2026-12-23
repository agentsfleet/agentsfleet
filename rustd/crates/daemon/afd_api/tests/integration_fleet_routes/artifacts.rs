//! A fenced runner publishes to private object storage, and only the settled
//! answer grants the current fleet reader access to the immutable bytes.
use super::{
    fixture::{Fixture, start_upload_bucket},
    json_body, mint, seed, send, send_with_headers,
};
use af_core::id::Uuid7;
use af_wire::artifact::{Action, Manifest, Transfer};
use afd_auth::scope::Scope;
use afd_fleet::upload::Uploads;
use axum::Router;
use axum::response::Response;
use http::{Method, StatusCode, header::RANGE};
use tower::ServiceExt as _;

const CSV: &[u8] = b"name\nexample.org\n";

const EXTRA_SLOTS: [u64; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 300];

fn reference(slot: u64) -> String {
    if slot == 0 {
        "/workspace/domains.csv".to_owned()
    } else {
        format!("/workspace/{slot}-domains.csv")
    }
}

async fn reserve(f: &Fixture, run: &Uuid7, slots: &[u64], data: &[u8]) {
    let runner: Uuid7 = sqlx::query_scalar("SELECT runner_id FROM loops.runs WHERE id=$1")
        .bind(run)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("runner");
    let files = slots
        .iter()
        .map(|&slot| Manifest {
            slot,
            call_number: slot + 1,
            reference: reference(slot),
            size_bytes: data.len() as u64,
            sha256: af_core::etag::sha256_hex(data),
        })
        .collect::<Vec<_>>();
    Uploads::reserve_report(
        &f.db,
        &af_crypto::entropy::Entropy::new(),
        &runner,
        run,
        1,
        &files,
    )
    .await
    .expect("reserve");
}

async fn transfer(
    router: &Router,
    token: &str,
    run: &Uuid7,
    header: Transfer,
    data: &[u8],
) -> Response {
    let mut body = serde_json::to_vec(&header).expect("header");
    body.push(b'\n');
    body.extend_from_slice(data);
    let request = http::Request::post(format!("/v1/runners/me/runs/{run}/artifacts"))
        .header(http::header::AUTHORIZATION, format!("Bearer {token}"))
        .header(http::header::CONTENT_TYPE, "application/octet-stream")
        .body(axum::body::Body::from(body))
        .expect("request");
    router.clone().oneshot(request).await.expect("response")
}

async fn publish(
    router: &Router,
    token: &str,
    run: &Uuid7,
    fence: u64,
    slot: u64,
    data: &[u8],
) -> StatusCode {
    transfer(
        router,
        token,
        run,
        Transfer {
            fencing_token: fence,
            slot,
            action: Action::Append(0),
        },
        data,
    )
    .await
    .status()
}

async fn finish(f: &Fixture, turn: &Uuid7) {
    let answer = std::iter::once(0)
        .chain(EXTRA_SLOTS)
        .map(|slot| format!("[Report]({})", reference(slot)))
        .collect::<Vec<_>>()
        .join(" ");
    sqlx::query("WITH moved AS (DELETE FROM loops.active_turns WHERE id=$1 RETURNING *)
        INSERT INTO loops.done_turns (id,thread_id,fleet_id,workspace_id,kind,actor,status,request_json,answer_text,run_fence,opened_at,settled_at,created_at,opening_counted)
        SELECT id,thread_id,fleet_id,workspace_id,kind,actor,'processed',request_json,$2,run_fence,opened_at,now(),created_at,true FROM moved")
        .bind(turn).bind(answer).execute(&mut *f.db.acquire().await.expect("conn")).await.expect("settle");
    sqlx::query("UPDATE loops.runs SET settled_at=now() WHERE turn_id=$1")
        .bind(turn)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("settle run");
}

async fn reads(f: &Fixture, router: &Router, path: &str) {
    assert_eq!(
        send(&f.router(), Method::GET, path, Some(&f.token), "")
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    let get = |range| send_with_headers(router, Method::GET, path, Some(&f.token), "", range);
    let saved = get(&[]).await;
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(saved.headers()["cache-control"], "private, no-store");
    assert!(
        saved.headers()["content-disposition"]
            .to_str()
            .expect("header")
            .ends_with("domains.csv")
    );
    assert_eq!(
        axum::body::to_bytes(saved.into_body(), CSV.len())
            .await
            .expect("file")
            .as_ref(),
        CSV
    );
    let partial = get(&[(RANGE, "bytes=1-3")]).await;
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        axum::body::to_bytes(partial.into_body(), 3)
            .await
            .expect("range")
            .as_ref(),
        b"ame"
    );
    assert_eq!(
        get(&[(RANGE, "bytes=999-")]).await.status(),
        StatusCode::RANGE_NOT_SATISFIABLE
    );
    assert_eq!(
        send(router, Method::GET, path, None, "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let denied = f.services(&[]).router();
    assert_eq!(
        send(&denied, Method::GET, path, Some(&f.token), "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn generated_file_fenced_publish_verified_download_and_retirement() {
    let (f, fleet, turn, token, run) = live_artifact_run().await;
    let (store, objects) = start_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let slots = std::iter::once(0).chain(EXTRA_SLOTS).collect::<Vec<_>>();
    reserve(&f, &run, &slots, CSV).await;
    reserve(&f, &run, &slots, CSV).await;
    let probe = Transfer {
        fencing_token: 1,
        slot: 0,
        action: Action::Probe,
    };
    assert_eq!(
        json_body(transfer(&router, &token, &run, probe, &[]).await).await["state"],
        "preparing"
    );
    assert_eq!(
        publish(&router, &token, &run, 1, 0, CSV).await,
        StatusCode::CONFLICT
    );
    assert!(objects.lock().expect("bucket").is_empty());
    let artifact: Uuid7 =
        sqlx::query_scalar("SELECT id FROM fleet.artifacts WHERE turn_id=$1 AND slot=0")
            .bind(&turn)
            .fetch_one(&mut *f.db.acquire().await.expect("conn"))
            .await
            .expect("binding");
    let detail = format!("{}/turns/{turn}", f.fleet(fleet.as_str()));
    let path = format!("{detail}/artifacts/{artifact}/download");
    let get = |url| send(&router, Method::GET, url, Some(&f.token), "");
    assert_eq!(get(&path).await.status(), StatusCode::NOT_FOUND);
    finish(&f, &turn).await;
    assert_eq!(get(&path).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        publish(&router, &token, &run, 1, 0, b"replacement").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        publish(&router, &token, &run, 1, 0, CSV).await,
        StatusCode::OK
    );
    assert_eq!(
        publish(&router, &token, &run, 1, 0, CSV).await,
        StatusCode::OK
    );
    assert_eq!(
        publish(&router, &token, &run, 2, 0, CSV).await,
        StatusCode::CONFLICT
    );
    assert_eq!(objects.lock().expect("bucket").len(), 1);
    for slot in EXTRA_SLOTS {
        assert_eq!(
            publish(&router, &token, &run, 1, slot, CSV).await,
            StatusCode::OK
        );
    }
    let answer = json_body(get(&detail).await).await;
    let files = answer["artifacts"].as_array().expect("files");
    assert_eq!(files.len(), 1 + EXTRA_SLOTS.len());
    assert_eq!(files[0]["id"], artifact.as_str());
    let last = files.last().expect("last");
    assert_eq!(last["reference"], reference(300));
    let last_id = last["id"].as_str().expect("id");
    reads(
        &f,
        &router,
        &format!("{detail}/artifacts/{last_id}/download"),
    )
    .await;
    let history = format!("{}/messages", f.fleet(fleet.as_str()));
    let thread = json_body(get(&history).await).await;
    assert!(
        thread["items"]
            .as_array()
            .expect("history")
            .iter()
            .any(|item| item["turn_id"] == turn.as_str()
                && item["artifacts"][0]["id"] == artifact.as_str())
    );
    reads(&f, &router, &path).await;
    for wrong in [&turn, &fleet, &artifact] {
        assert_eq!(
            send(
                &router,
                Method::GET,
                &path.replace(wrong.as_str(), mint().as_str()),
                Some(&f.token),
                ""
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }
    for file in objects.lock().expect("bucket").values_mut() {
        file[0] ^= 1;
    }
    assert_eq!(get(&path).await.status(), StatusCode::SERVICE_UNAVAILABLE);
    retire(&f, &fleet, &turn, &artifact).await;
    f.cleanup().await;
}

async fn retire(f: &Fixture, fleet: &Uuid7, turn: &Uuid7, artifact: &Uuid7) {
    sqlx::query("DELETE FROM fleet.fleets WHERE id=$1")
        .bind(fleet)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("forget");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM fleet.artifacts WHERE turn_id=$1")
        .bind(turn)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("retirement");
    assert_eq!(count, 0);
    let queued: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runner.checkpoint_purges WHERE checkpoint_object_id=$1)",
    )
    .bind(artifact)
    .fetch_one(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("purge queue");
    assert!(queued);
}

async fn live_artifact_run() -> (Fixture, Uuid7, Uuid7, String, Uuid7) {
    let f = Fixture::create().await;
    let created = f.create_fleet(&f.router(), &f.token).await;
    let id = |key| {
        Uuid7::parse(
            created
                .pointer(key)
                .and_then(serde_json::Value::as_str)
                .expect("id"),
        )
        .expect("uuid")
    };
    let (fleet, turn) = (id("/fleet/id"), id("/accepted/turn_id"));
    let (token, run) = seed::live_run(&f, &fleet, &turn).await;
    (f, fleet, turn, token, run)
}

#[tokio::test]
async fn generated_file_invalid_requests_never_reserve_a_slot() {
    let (f, _, turn, token, run) = live_artifact_run().await;
    let (store, objects) = start_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let route = format!("/v1/runners/me/runs/{run}/artifacts");
    for body in [
        "{}",
        "invalid\\n",
        "{}\n",
        "{\"slot\":0,\"action\":\"probe\",\"fencing_token\":1}\nextra",
    ] {
        assert_eq!(
            send(&router, Method::POST, &route, Some(&token), body)
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let invalid = Manifest {
        slot: 0,
        call_number: 1,
        reference: "/workspace/.env".into(),
        size_bytes: 5,
        sha256: "a".repeat(64),
    };
    assert!(
        Uploads::reserve_report(
            &f.db,
            &af_crypto::entropy::Entropy::new(),
            &mint(),
            &run,
            1,
            &[invalid]
        )
        .await
        .is_err()
    );
    assert_eq!(objects.lock().expect("bucket").len(), 0);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM fleet.artifacts WHERE turn_id=$1")
        .bind(&turn)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("slots");
    assert_eq!(count, 0);
    f.cleanup().await;
}

#[tokio::test]
async fn generated_file_unreachable_bucket_does_not_confirm_a_slot() {
    let (f, _, turn, token, run) = live_artifact_run().await;
    let store = super::fixture::start_unreachable_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    reserve(&f, &run, &[0], CSV).await;
    finish(&f, &turn).await;
    assert_eq!(
        publish(&router, &token, &run, 1, 0, CSV).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let confirmed: bool =
        sqlx::query_scalar("SELECT stored_at IS NOT NULL FROM fleet.artifacts WHERE turn_id=$1")
            .bind(&turn)
            .fetch_one(&mut *f.db.acquire().await.expect("conn"))
            .await
            .expect("reservation");
    assert!(!confirmed);
    f.cleanup().await;
}

#[tokio::test]
async fn generated_file_deleted_during_put_requeues_the_orphan() {
    let (f, _, turn, token, run) = live_artifact_run().await;
    let pause = std::sync::Arc::new(super::bucket::PutPause::default());
    let (store, objects) = super::fixture::upload_bucket_with_pause(
        &f.db,
        &f.workspace,
        Some(std::sync::Arc::clone(&pause)),
    )
    .await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    reserve(&f, &run, &[0], CSV).await;
    finish(&f, &turn).await;
    let forget = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), pause.started.notified())
            .await
            .expect("PUT started");
        let mut conn = f.db.acquire().await.expect("conn");
        let id: Uuid7 =
            sqlx::query_scalar("DELETE FROM fleet.artifacts WHERE turn_id=$1 RETURNING id")
                .bind(&turn)
                .fetch_one(&mut *conn)
                .await
                .expect("delete reservation");
        // The original purge has already run before the late PUT arrives.
        sqlx::query("DELETE FROM runner.checkpoint_purges WHERE checkpoint_object_id=$1")
            .bind(&id)
            .execute(&mut *conn)
            .await
            .expect("consume purge");
        pause.resume.notify_one();
        id
    };
    let (status, id) = tokio::join!(publish(&router, &token, &run, 1, 0, CSV), forget);
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(objects.lock().expect("bucket").len(), 1);
    let queued: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runner.checkpoint_purges WHERE checkpoint_object_id=$1)",
    )
    .bind(id)
    .fetch_one(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("purge");
    assert!(queued);
    f.cleanup().await;
}

#[tokio::test]
async fn generated_file_resumes_verified_blocks_and_isolates_control_actions() {
    let (f, fleet, turn, token, run) = live_artifact_run().await;
    let (store, objects) = start_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let width = usize::try_from(af_wire::artifact::BLOCK_BYTES).expect("block size");
    let mut data = vec![42; width];
    data.extend_from_slice(&[0, 255, 33]);
    reserve(&f, &run, &[0, 1, 2], &data).await;
    finish(&f, &turn).await;
    let detail = format!("{}/turns/{turn}", f.fleet(fleet.as_str()));
    let read = || send(&router, Method::GET, &detail, Some(&f.token), "");
    let metadata = json_body(read().await).await;
    let url = |slot: usize| {
        format!(
            "{detail}/artifacts/{}/download",
            metadata["artifacts"][slot]["id"].as_str().expect("id")
        )
    };
    let request = |slot, action| Transfer {
        slot,
        action,
        fencing_token: 1,
    };
    let probe = || transfer(&router, &token, &run, request(0, Action::Probe), &[]);
    assert_eq!(json_body(probe().await).await["received_bytes"], 0);
    for slot in [0, 1] {
        assert_eq!(
            publish(&router, &token, &run, 1, slot, &data[..width]).await,
            StatusCode::OK
        );
    }
    let progress = json_body(read().await).await;
    assert_eq!(
        progress["artifacts"][0]["progress"]["received_bytes"],
        width
    );
    assert_eq!(json_body(probe().await).await["received_bytes"], width);
    assert_eq!(
        publish(&router, &token, &run, 1, 0, &data[..width]).await,
        StatusCode::OK
    );
    assert_eq!(objects.lock().expect("bucket").len(), 2);
    let patch = async |slot, body: &str| {
        send(&router, Method::PATCH, &url(slot), Some(&f.token), body)
            .await
            .status()
    };
    assert_eq!(patch(1, "bad").await, StatusCode::BAD_REQUEST);
    let denied = f.services(&[]).router();
    assert_eq!(
        send(
            &denied,
            Method::PATCH,
            &url(1),
            Some(&f.token),
            r#""cancel""#
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(patch(1, r#""cancel""#).await, StatusCode::NO_CONTENT);
    assert_eq!(patch(1, r#""retry""#).await, StatusCode::NOT_FOUND);
    let pause = transfer(&router, &token, &run, request(0, Action::Interrupt), &[]).await;
    assert_eq!(json_body(pause).await["state"], "interrupted");
    assert_eq!(json_body(probe().await).await["state"], "interrupted");
    assert_eq!(patch(0, r#""retry""#).await, StatusCode::NO_CONTENT);
    assert_eq!(json_body(probe().await).await["state"], "uploading");
    let next = request(0, Action::Append(width as u64));
    assert_eq!(
        transfer(&router, &token, &run, next, &data[width..])
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(json_body(probe().await).await["state"], "ready");
    let response = send(&router, Method::GET, &url(0), Some(&f.token), "").await;
    assert_eq!(
        axum::body::to_bytes(response.into_body(), data.len())
            .await
            .expect("saved")
            .as_ref(),
        data
    );
    let response = send_with_headers(
        &router,
        Method::GET,
        &url(0),
        Some(&f.token),
        "",
        &[(RANGE, &format!("bytes={}-", width - 1))],
    )
    .await;
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 4)
            .await
            .expect("range")
            .as_ref(),
        &data[width - 1..]
    );
    sqlx::query("UPDATE fleet.artifacts SET expires_at=now() WHERE turn_id=$1 AND slot=2")
        .bind(&turn)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("expire");
    let metadata = json_body(read().await).await;
    assert_eq!(metadata["artifacts"][1]["progress"]["state"], "cancelled");
    assert_eq!(metadata["artifacts"][2]["progress"]["state"], "expired");
    f.cleanup().await;
}
