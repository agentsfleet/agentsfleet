//! A fenced runner publishes to private object storage, and only the settled
//! answer grants the current fleet reader access to the immutable bytes.
use super::{
    fixture::{Fixture, start_upload_bucket},
    json_body, mint, seed, send, send_with_headers,
};
use af_core::id::Uuid7;
use afd_auth::scope::Scope;
use axum::Router;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use http::{Method, StatusCode, header::RANGE};
use serde_json::json;

const CSV: &[u8] = b"name\nexample.org\n";

async fn publish(router: &Router, token: &str, run: &Uuid7, fence: u64, data: &[u8]) -> StatusCode {
    let body = json!({"fencing_token":fence,"slot":0,"call_number":1,"reference":"/workspace/domains.csv",
        "sha256":af_core::etag::sha256_hex(data),"data":BASE64_STANDARD.encode(data)});
    send(
        router,
        Method::POST,
        &format!("/v1/runners/me/runs/{run}/artifacts"),
        Some(token),
        &body.to_string(),
    )
    .await
    .status()
}

async fn finish(f: &Fixture, turn: &Uuid7) {
    sqlx::query("WITH moved AS (DELETE FROM loops.active_turns WHERE id=$1 RETURNING *)
        INSERT INTO loops.done_turns (id,thread_id,fleet_id,workspace_id,kind,actor,status,request_json,answer_text,run_fence,opened_at,settled_at,created_at,opening_counted)
        SELECT id,thread_id,fleet_id,workspace_id,kind,actor,'processed',request_json,'[Report](/workspace/domains.csv)',run_fence,opened_at,now(),created_at,true FROM moved")
        .bind(turn).execute(&mut *f.db.acquire().await.expect("conn")).await.expect("settle");
}

async fn reads(f: &Fixture, router: &Router, path: &str) {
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
    let (store, objects) = start_upload_bucket(&f.db, &f.workspace).await;
    let router = f
        .services(&Scope::ALL)
        .with_upload_storage(f.db.clone(), store)
        .with_live_runs(f.db.clone())
        .router();
    assert_eq!(publish(&router, &token, &run, 1, CSV).await, StatusCode::OK);
    assert_eq!(publish(&router, &token, &run, 1, CSV).await, StatusCode::OK);
    assert_eq!(
        publish(&router, &token, &run, 1, b"replacement").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        publish(&router, &token, &run, 2, CSV).await,
        StatusCode::CONFLICT
    );
    assert_eq!(objects.lock().expect("bucket").len(), 1);
    let artifact: Uuid7 = sqlx::query_scalar("SELECT id FROM fleet.artifacts WHERE turn_id=$1")
        .bind(&turn)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("binding");
    let detail = format!("{}/turns/{turn}", f.fleet(fleet.as_str()));
    let path = format!("{detail}/artifacts/{artifact}/download");
    let get = |url| send(&router, Method::GET, url, Some(&f.token), "");
    assert_eq!(get(&path).await.status(), StatusCode::NOT_FOUND);
    finish(&f, &turn).await;
    assert_eq!(
        json_body(get(&detail).await).await["artifacts"][0]["id"],
        artifact.as_str()
    );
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
    objects
        .lock()
        .expect("bucket")
        .values_mut()
        .next()
        .expect("file")[0] ^= 1;
    assert_eq!(get(&path).await.status(), StatusCode::SERVICE_UNAVAILABLE);
    sqlx::query("DELETE FROM fleet.fleets WHERE id=$1")
        .bind(&fleet)
        .execute(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("forget");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM fleet.artifacts WHERE turn_id=$1")
        .bind(&turn)
        .fetch_one(&mut *f.db.acquire().await.expect("conn"))
        .await
        .expect("retirement");
    assert_eq!(count, 0);
    let queued: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM runner.checkpoint_purges WHERE checkpoint_object_id=$1)",
    )
    .bind(&artifact)
    .fetch_one(&mut *f.db.acquire().await.expect("conn"))
    .await
    .expect("purge queue");
    assert!(queued);
    f.cleanup().await;
}
