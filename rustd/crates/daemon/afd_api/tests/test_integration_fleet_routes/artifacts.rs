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
    match slot {
        0 => "/workspace/domains.csv".to_owned(),
        300 => longest_reference(),
        _ => format!("/workspace/{slot}-domains.csv"),
    }
}

/// The longest path one index row holds, in digests, which nothing compresses.
fn longest_reference() -> String {
    let mut path = "/workspace/".to_owned();
    for folder in 0_u8..64 {
        path.push_str(&af_core::etag::sha256_hex(&[folder]));
        path.push('/');
    }
    path.truncate(2_668 - "/domains.csv".len());
    path.push_str("/domains.csv");
    path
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

async fn reads(f: &Fixture, router: &Router, path: &str, data: &[u8]) {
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
        axum::body::to_bytes(saved.into_body(), data.len())
            .await
            .expect("file")
            .as_ref(),
        data
    );
    let partial = get(&[(RANGE, "bytes=1-3")]).await;
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        axum::body::to_bytes(partial.into_body(), 3)
            .await
            .expect("range")
            .as_ref(),
        &data[1..4]
    );
    assert_eq!(
        get(&[(RANGE, &format!("bytes={}-", data.len()))])
            .await
            .status(),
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
    let get = async |url: &str| send(&router, Method::GET, url, Some(&f.token), "").await;
    assert_eq!(get(&path).await.status(), StatusCode::NOT_FOUND);
    finish(&f, &turn).await;
    assert_eq!(get(&path).await.status(), StatusCode::NOT_FOUND);
    let altered = [0; CSV.len()];
    for (fence, data, status) in [
        (1, b"short".as_slice(), StatusCode::BAD_REQUEST),
        (1, &altered, StatusCode::BAD_REQUEST),
        (1, CSV, StatusCode::OK),
        (1, CSV, StatusCode::OK),
        (1, &altered, StatusCode::BAD_REQUEST),
        (2, CSV, StatusCode::CONFLICT),
    ] {
        assert_eq!(publish(&router, &token, &run, fence, 0, data).await, status);
    }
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
        CSV,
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
    reads(&f, &router, &path, CSV).await;
    for wrong in [&turn, &fleet, &artifact] {
        let other = path.replace(wrong.as_str(), mint().as_str());
        assert_eq!(get(&other).await.status(), StatusCode::NOT_FOUND);
    }
    for file in objects.lock().expect("bucket").values_mut() {
        file[0] ^= 1;
    }
    assert_eq!(get(&path).await.status(), StatusCode::SERVICE_UNAVAILABLE);
    for file in objects.lock().expect("bucket").values_mut() {
        file.truncate(CSV.len() - 1);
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
    artifact_run(Fixture::create().await).await
}

async fn artifact_run(f: Fixture) -> (Fixture, Uuid7, Uuid7, String, Uuid7) {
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
    for reference in [
        "/workspace/.env".to_owned(),
        format!("{}x", longest_reference()),
    ] {
        let invalid = Manifest {
            slot: 0,
            call_number: 1,
            reference,
            size_bytes: 5,
            sha256: "a".repeat(64),
        };
        let reserved = Uploads::reserve_report(
            &f.db,
            &af_crypto::entropy::Entropy::new(),
            &mint(),
            &run,
            1,
            &[invalid],
        )
        .await;
        assert!(reserved.is_err_and(|refused| refused.code().as_str() == "UZ-REQ-001"));
    }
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
async fn generated_file_skips_readback_only_for_a_new_checksum_confirmed_put() {
    use std::sync::{Arc, atomic::Ordering};

    let (f, _, turn, token, run) = live_artifact_run().await;
    let pause = Arc::new(super::bucket::PutPause::default());
    let (store, objects) =
        super::fixture::upload_bucket_with_pause(&f.db, &f.workspace, Some(Arc::clone(&pause)))
            .await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    reserve(&f, &run, &[0, 1, 2], CSV).await;
    finish(&f, &turn).await;
    let put = |slot, reply| {
        *pause.checksum_reply.lock().expect("reply") = reply;
        if pause.refuse.lock().expect("refusal").as_ref() != Some(&Method::PUT) {
            pause.resume.notify_one();
        }
        publish(&router, &token, &run, 1, slot, CSV)
    };
    let reads = || pause.reads.load(Ordering::Relaxed);
    *pause.refuse.lock().expect("refusal") = Some(Method::PUT);
    assert_eq!(put(0, None).await, StatusCode::SERVICE_UNAVAILABLE);
    *pause.refuse.lock().expect("refusal") = None;
    assert_eq!(put(0, None).await, StatusCode::OK);
    assert_eq!(reads(), 0);
    assert_eq!(put(1, Some("")).await, StatusCode::OK);
    assert_eq!(reads(), 1);
    // A bad acknowledgement leaves the object in storage but the file unconfirmed.
    assert_eq!(
        put(2, Some("x-amz-checksum-sha256: invalid\r\n")).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(reads(), 1);
    let id: Uuid7 = sqlx::query_scalar(
        "SELECT id FROM fleet.artifacts WHERE turn_id=$1 AND slot=2 AND stored_at IS NULL",
    )
    .bind(&turn)
    .fetch_one(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("unconfirmed file");
    let path = format!("/route-test/workspaces/{}/objects/{id}", f.workspace);
    let corrupt = || {
        objects
            .lock()
            .expect("bucket")
            .get_mut(&path)
            .expect("object")[0] ^= 1;
    };
    // A create-only retry cannot replace a pre-existing object or trust its PUT headers.
    corrupt();
    assert_eq!(put(2, None).await, StatusCode::BAD_REQUEST);
    assert_eq!(reads(), 2);
    corrupt();
    *pause.refuse.lock().expect("refusal") = Some(Method::GET);
    assert_eq!(put(2, None).await, StatusCode::SERVICE_UNAVAILABLE);
    *pause.refuse.lock().expect("refusal") = None;
    assert_eq!(put(2, None).await, StatusCode::OK);
    // 2 prior reads + 4 refused attempts (1 initial + 3 FS15 retries) + 1 successful read.
    assert_eq!(reads(), 7);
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
async fn generated_file_resumes_native_multipart_and_isolates_control_actions() {
    let (f, fleet, turn, token, run) = live_artifact_run().await;
    let (store, objects) = start_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let width = usize::try_from(af_wire::artifact::PART_BYTES).expect("part size");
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
    let first = |slot| publish(&router, &token, &run, 1, slot, &data[..width]);
    for slot in [0, 1, 2] {
        assert_eq!(first(slot).await, StatusCode::OK);
    }
    let progress = json_body(read().await).await;
    let received = &progress["artifacts"][0]["progress"]["received_bytes"];
    assert_eq!(*received, width);
    assert_eq!(json_body(probe().await).await["received_bytes"], width);
    assert_eq!(first(0).await, StatusCode::OK);
    assert!(
        objects
            .lock()
            .expect("bucket")
            .keys()
            .all(|key| key.contains('?'))
    );
    let wrong = request(2, Action::Append(width as u64));
    let rejected = transfer(&router, &token, &run, wrong, b"bad").await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    let patch = async |slot, body: &str| {
        send(&router, Method::PATCH, &url(slot), Some(&f.token), body)
            .await
            .status()
    };
    assert_eq!(patch(1, "bad").await, StatusCode::BAD_REQUEST);
    let denied = f.services(&[]).router();
    let cancel = r#""cancel""#;
    let refused = send(&denied, Method::PATCH, &url(1), Some(&f.token), cancel).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(patch(1, cancel).await, StatusCode::NO_CONTENT);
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
    reads(&f, &router, &url(0), &data).await;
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

#[tokio::test]
async fn generated_file_recovers_expired_sessions_and_lost_completion_without_extra_objects() {
    let (f, fleet, turn, token, run) = live_artifact_run().await;
    let (store, objects) = start_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let width = usize::try_from(af_wire::artifact::PART_BYTES).expect("part size");
    let mut data = vec![7; width];
    data.extend_from_slice(b"tail");
    reserve(&f, &run, &[0], &data).await;
    finish(&f, &turn).await;
    let first = || publish(&router, &token, &run, 1, 0, &data[..width]);
    let last = || {
        transfer(
            &router,
            &token,
            &run,
            Transfer {
                fencing_token: 1,
                slot: 0,
                action: Action::Append(width as u64),
            },
            &data[width..],
        )
    };
    let statuses: [StatusCode; 2] = tokio::join!(first(), first()).into();
    assert!(statuses.contains(&StatusCode::OK));
    for status in statuses {
        assert!(matches!(status, StatusCode::OK | StatusCode::CONFLICT));
    }
    // Only the winning multipart ID and its first part may survive the race.
    assert_eq!(objects.lock().expect("bucket").len(), 2);
    objects.lock().expect("bucket").clear();
    assert_eq!(last().await.status(), StatusCode::CONFLICT);
    assert_eq!(first().await, StatusCode::OK);
    let id: Uuid7 = sqlx::query_scalar("SELECT id FROM fleet.artifacts WHERE turn_id=$1")
        .bind(&turn)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("file");
    // R2 committed the object but the daemon lost the completion acknowledgement.
    {
        let mut bucket = objects.lock().expect("bucket");
        let key = bucket
            .keys()
            .next()
            .expect("session")
            .split_once('?')
            .expect("id")
            .0
            .to_owned();
        bucket.clear();
        bucket.insert(key, data.clone())
    };
    assert_eq!(json_body(last().await).await["state"], "ready");
    assert_eq!(json_body(last().await).await["state"], "ready");
    assert_eq!(objects.lock().expect("bucket").len(), 1);
    let released:bool=sqlx::query_scalar(
        "SELECT multipart_id IS NULL AND cardinality(part_etags)=0 FROM fleet.artifacts WHERE id=$1",
    ).bind(&id).fetch_one(&mut *f.db.acquire().await.expect("conn")).await.expect("receipts");
    assert!(released);
    let path = format!(
        "{}/turns/{turn}/artifacts/{id}/download",
        f.fleet(fleet.as_str())
    );
    reads(&f, &router, &path, &data).await;
    objects
        .lock()
        .expect("bucket")
        .values_mut()
        .next()
        .expect("object")[width] ^= 1;
    let suffix = send_with_headers(
        &router,
        Method::GET,
        &path,
        Some(&f.token),
        "",
        &[(RANGE, "bytes=-4")],
    )
    .await;
    assert_eq!(suffix.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response = send(&router, Method::GET, &path, Some(&f.token), "").await;
    axum::body::to_bytes(response.into_body(), data.len())
        .await
        .expect_err("the damaged tail must abort the download");
    f.cleanup().await;
}

#[tokio::test]
async fn generated_file_cancel_during_multipart_creation_aborts_the_unclaimed_session() {
    use std::sync::Arc;
    let (f, fleet, turn, token, run) = live_artifact_run().await;
    let pause = Arc::new(super::bucket::PutPause {
        pause_create: true,
        ..Default::default()
    });
    let (store, objects) =
        super::fixture::upload_bucket_with_pause(&f.db, &f.workspace, Some(Arc::clone(&pause)))
            .await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let width = usize::try_from(af_wire::artifact::PART_BYTES).expect("part size");
    let data = vec![5; width + 1];
    reserve(&f, &run, &[0], &data).await;
    finish(&f, &turn).await;
    let id: Uuid7 = sqlx::query_scalar("SELECT id FROM fleet.artifacts WHERE turn_id=$1")
        .bind(&turn)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("file");
    let path = format!(
        "{}/turns/{turn}/artifacts/{id}/download",
        f.fleet(fleet.as_str())
    );
    let cancel = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), pause.started.notified())
            .await
            .expect("multipart creation started");
        let reply = send(&router, Method::PATCH, &path, Some(&f.token), r#""cancel""#).await;
        assert_eq!(reply.status(), StatusCode::NO_CONTENT);
        pause.resume.notify_one();
    };
    let (status, ()) = tokio::join!(publish(&router, &token, &run, 1, 0, &data[..width]), cancel);
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(objects.lock().expect("bucket").is_empty());
    f.cleanup().await;
}

#[tokio::test]
async fn generated_file_cancel_aborts_the_session_and_retries_a_failed_abort() {
    use afd_fleet::durable_task::{
        CheckpointMaintenanceCursor, DurableTaskLifecycle as _, DurableTasks,
    };
    use std::sync::Arc;

    // Maintenance claims all due work, so run it in its own migrated database.
    let db = afd_db::test_util::TestDatabase::create().await;
    let owner = db.open(afd_db::config::DbRole::Migrator, &[]).await;
    afd_db::Migrator::new().run(&owner).await.expect("migrate");
    owner.close().await;
    let (f, fleet, turn, token, run) = artifact_run(Fixture::in_database(db).await).await;
    let pause = Arc::new(super::bucket::PutPause::default());
    let (store, objects) =
        super::fixture::upload_bucket_with_pause(&f.db, &f.workspace, Some(Arc::clone(&pause)))
            .await;
    let bus = afd_bus::test_util::unreachable();
    let mut deps = crate::harness::durable_task_dependencies(f.db.clone());
    deps.storage = Some((*store).clone());
    let tasks = DurableTasks::new(
        afd_fleet::run::Runs::new(
            f.db.clone(),
            bus.clone(),
            af_crypto::entropy::Entropy::new(),
        ),
        afd_turns::Turns::for_tests(f.db.clone(), bus),
        deps,
    );
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    let width = usize::try_from(af_wire::artifact::PART_BYTES).expect("part size");
    let data = vec![5; width + 1];
    reserve(&f, &run, &[0], &data).await;
    reserve(&f, &run, &[1], CSV).await;
    finish(&f, &turn).await;
    *pause.refuse.lock().expect("refusal") = Some(Method::PUT);
    assert_eq!(
        publish(&router, &token, &run, 1, 0, &data[..width]).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    *pause.refuse.lock().expect("refusal") = None;
    for (slot, bytes) in [(0, &data[..width]), (1, CSV)] {
        pause.resume.notify_one();
        assert_eq!(
            publish(&router, &token, &run, 1, slot, bytes).await,
            StatusCode::OK
        );
    }
    let changed = vec![6; width];
    assert_eq!(
        publish(&router, &token, &run, 1, 0, &changed).await,
        StatusCode::BAD_REQUEST
    );
    let (id, session): (Uuid7, String) =
        sqlx::query_as("SELECT id, multipart_id FROM fleet.artifacts WHERE turn_id=$1 AND slot=0")
            .bind(&turn)
            .fetch_one(&mut *f.db.acquire().await.expect("conn"))
            .await
            .expect("file");
    let path = format!(
        "{}/turns/{turn}/artifacts/{id}/download",
        f.fleet(fleet.as_str())
    );
    let reply = send(&router, Method::PATCH, &path, Some(&f.token), r#""cancel""#).await;
    assert_eq!(reply.status(), StatusCode::NO_CONTENT);
    retire(&f, &fleet, &turn, &id).await;

    // A failed AbortMultipartUpload must not stop cleanup of the other object.
    let mut cursor = CheckpointMaintenanceCursor::default();
    *pause.refuse.lock().expect("refusal") = Some(Method::DELETE);
    let pass = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("purge");
    assert_eq!((pass.purged, pass.deferred), (1, 1));
    assert_eq!(objects.lock().expect("bucket").len(), 2);
    let queued: String = sqlx::query_scalar(
        "UPDATE runner.checkpoint_purges SET next_attempt_at=now() WHERE checkpoint_object_id=$1 RETURNING multipart_id",
    )
    .bind(&id)
    .fetch_one(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("abort ID");
    assert_eq!(queued, session);
    *pause.refuse.lock().expect("refusal") = None;
    let pass = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("retry");
    assert_eq!((pass.purged, pass.deferred), (1, 0));
    assert!(objects.lock().expect("bucket").is_empty());
    f.cleanup().await;
}
