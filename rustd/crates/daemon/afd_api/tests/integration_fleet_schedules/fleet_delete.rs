//! Deleting a fleet cascades its native PostgreSQL schedules and timers in one
//! transaction, while a stale `If-Match` tag refuses before touching anything.

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Fixture, NIGHTLY, create_with, field};
use crate::harness::{Fleet, json_body, send, send_with_headers};

const SUBJECT_CASCADE: &str = "user_live_fleet_delete_schedule_cascade";
const SUBJECT_STALE: &str = "user_live_fleet_delete_stale_tag";
const SUBJECT_EMPTY: &str = "user_live_fleet_delete_no_schedules";

fn router(fixture: &Fixture, subject: &str) -> axum::Router {
    Fleet::live(
        fixture.database.clone(),
        subject,
        ScopeSet::from_scopes(&[
            Scope::FleetRead,
            Scope::FleetAdmin,
            Scope::ScheduleRead,
            Scope::ScheduleWrite,
        ]),
    )
    .with_live_api_key(&fixture.token, subject)
    .with_owned_workspace(fixture.workspace.clone())
    .router()
}

fn fleet_path(fixture: &Fixture) -> String {
    format!(
        "/v1/workspaces/{}/fleets/{}",
        fixture.workspace.as_str(),
        fixture.fleet.as_str()
    )
}

async fn fleet_tag(router: &axum::Router, fixture: &Fixture) -> String {
    let read = send(
        router,
        Method::GET,
        &fleet_path(fixture),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(read.status(), StatusCode::OK, "the fleet is readable");
    read.headers()
        .get(http::header::ETAG)
        .and_then(|tag| tag.to_str().ok())
        .expect("a fleet read carries its tag")
        .to_owned()
}

async fn delete_fleet(router: &axum::Router, fixture: &Fixture, tag: &str) -> (StatusCode, Value) {
    let response = send_with_headers(
        router,
        Method::DELETE,
        &fleet_path(fixture),
        Some(&fixture.token),
        "",
        &[(http::header::IF_MATCH, tag)],
    )
    .await;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("a test response body is small and in memory");
    let document = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("a refusal is JSON")
    };
    (status, document)
}

async fn schedule(router: &axum::Router, fixture: &Fixture, id: &str) -> Value {
    let read = send(
        router,
        Method::GET,
        &fixture.one(id),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(read.status(), StatusCode::OK, "the schedule survives");
    json_body(read).await
}

async fn nightly(router: &axum::Router, fixture: &Fixture) -> String {
    let (status, created) = create_with(
        router,
        fixture,
        json!({ "cron": NIGHTLY, "message": "run the nightly repair" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    field(&created, "schedule_id").to_owned()
}

#[tokio::test]
async fn a_fleet_delete_cascades_native_schedules_and_timers() {
    let fixture = Fixture::create(SUBJECT_CASCADE).await;
    fixture.seed().await;
    let router = router(&fixture, SUBJECT_CASCADE);
    let _id = nightly(&router, &fixture).await;
    let tag = fleet_tag(&router, &fixture).await;

    let (status, body) = delete_fleet(&router, &fixture, &tag).await;

    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let mut conn = fixture.database.acquire().await.expect("db conn");
    let schedules_left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM fleet.schedules WHERE fleet_id = $1")
            .bind(&fixture.fleet)
            .fetch_one(&mut *conn)
            .await
            .expect("count schedules");
    let timers_left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM loops.timers WHERE fleet_id = $1")
            .bind(&fixture.fleet)
            .fetch_one(&mut *conn)
            .await
            .expect("count timers");
    assert_eq!(schedules_left, 0);
    assert_eq!(timers_left, 0);
    fixture.cleanup().await;
}

#[tokio::test]
async fn a_stale_fleet_tag_refuses_before_any_schedule_is_removed() {
    let fixture = Fixture::create(SUBJECT_STALE).await;
    fixture.seed().await;
    let router = router(&fixture, SUBJECT_STALE);
    let id = nightly(&router, &fixture).await;
    let tag = fleet_tag(&router, &fixture).await;
    let stale = af_core::etag::versioned(&fixture.fleet, i64::MAX);
    assert_ne!(stale, tag, "the case needs a tag that is not current");

    let (status, refused) = delete_fleet(&router, &fixture, &stale).await;

    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{refused}");
    assert_eq!(
        field(&refused, "error_code"),
        error_code::FLEET_STALE.as_str()
    );
    let kept = schedule(&router, &fixture, &id).await;
    assert_eq!(
        field(&kept, "status"),
        "active",
        "a delete refused for its tag leaves the schedule's intent alone: {kept}"
    );
    fixture.cleanup().await;
}

#[tokio::test]
async fn a_fleet_with_no_schedules_deletes_cleanly() {
    let fixture = Fixture::create(SUBJECT_EMPTY).await;
    fixture.seed().await;
    let router = router(&fixture, SUBJECT_EMPTY);
    let tag = fleet_tag(&router, &fixture).await;

    let (status, body) = delete_fleet(&router, &fixture, &tag).await;

    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let gone = send(
        &router,
        Method::GET,
        &fleet_path(&fixture),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND, "the fleet is gone");
    fixture.cleanup().await;
}
