//! A fleet holds as many schedules as it is given, lists every one, and a fleet
//! delete cascades all `fleet.schedules` and `loops.timers` cleanly.

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::json;

use super::{Fixture, NIGHTLY, create_with, schedules};
use crate::harness::{Fleet, json_body, send, send_with_headers};

const SUBJECT_MANY: &str = "user_live_fleet_schedules_many_and_cascade";

/// More schedules than one list page of any other route holds.
const SEEDED: usize = 120;

#[tokio::test]
async fn test_integration_many_schedules_list_whole_and_fleet_delete_cascades() {
    let fixture = Fixture::create(SUBJECT_MANY).await;
    fixture.seed().await;
    fixture.fill_schedules_with_source(SEEDED, "fleet").await;
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT_MANY,
        ScopeSet::from_scopes(&[
            Scope::FleetRead,
            Scope::FleetAdmin,
            Scope::ScheduleRead,
            Scope::ScheduleWrite,
        ]),
    )
    .with_live_api_key(&fixture.token, SUBJECT_MANY)
    .with_owned_workspace(fixture.workspace.clone())
    .router();

    let (status, body) = create_with(
        &router,
        &fixture,
        json!({ "cron": NIGHTLY, "message": "one more" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let listed = json_body(
        send(
            &router,
            Method::GET,
            &fixture.collection(),
            Some(&fixture.token),
            "",
        )
        .await,
    )
    .await;
    assert_eq!(schedules(&listed).len(), SEEDED + 1);

    delete_fleet_and_verify_cascade(&router, &fixture).await;
    fixture.cleanup().await;
}

async fn delete_fleet_and_verify_cascade(router: &axum::Router, fixture: &Fixture) {
    let fleet_url = format!(
        "/v1/workspaces/{}/fleets/{}",
        fixture.workspace.as_str(),
        fixture.fleet.as_str()
    );
    let read = send(router, Method::GET, &fleet_url, Some(&fixture.token), "").await;
    assert_eq!(read.status(), StatusCode::OK);
    let etag = read
        .headers()
        .get(http::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("fleet etag")
        .to_owned();
    let deleted = send_with_headers(
        router,
        Method::DELETE,
        &fleet_url,
        Some(&fixture.token),
        "",
        &[(http::header::IF_MATCH, etag.as_str())],
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);

    let mut conn = fixture.database.acquire().await.expect("db conn");
    let remaining_schedules: i64 =
        sqlx::query_scalar("SELECT count(*) FROM fleet.schedules WHERE fleet_id = $1")
            .bind(&fixture.fleet)
            .fetch_one(&mut *conn)
            .await
            .expect("count schedules");
    let remaining_timers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM loops.timers WHERE fleet_id = $1")
            .bind(&fixture.fleet)
            .fetch_one(&mut *conn)
            .await
            .expect("count timers");
    assert_eq!(remaining_schedules, 0, "schedules cascaded on fleet delete");
    assert_eq!(remaining_timers, 0, "timers cascaded on fleet delete");
    let gone = send(router, Method::GET, &fleet_url, Some(&fixture.token), "").await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND, "the fleet is gone");
}
