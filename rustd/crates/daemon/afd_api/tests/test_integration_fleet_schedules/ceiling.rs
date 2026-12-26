//! A fleet holds as many schedules as it is given, lists every one a page at a
//! time, and a fleet
//! delete cascades all `fleet.schedules` and `loops.timers` cleanly.

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::json;

use super::{Fixture, NIGHTLY, create_with, field, schedules};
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

    let first = read(&router, &fixture, "").await;
    assert_eq!(schedules(&first).len(), 50, "one page when none is asked");
    assert_first_page_opens_the_fleet(&router, &fixture, &first).await;
    let (mut seen, pages) = every_page(&router, &fixture).await;
    assert_eq!((seen.len(), pages), (SEEDED + 1, 2));
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), SEEDED + 1, "each schedule once");
    let refused = read(&router, &fixture, "?starting_after=page-2").await;
    assert_eq!(field(&refused, "error_code"), "UZ-REQ-001", "{refused}");

    delete_fleet_and_verify_cascade(&router, &fixture).await;
    fixture.cleanup().await;
}

/// One page of the fleet's schedules, as `query` asks for it.
async fn read(router: &axum::Router, fixture: &Fixture, query: &str) -> serde_json::Value {
    let path = format!("{}{query}", fixture.collection());
    json_body(send(router, Method::GET, &path, Some(&fixture.token), "").await).await
}

/// Every schedule's id, read 100 at a time along the cursor, and how many
/// pages that took.
async fn every_page(router: &axum::Router, fixture: &Fixture) -> (Vec<String>, usize) {
    let mut seen = Vec::new();
    let mut page = read(router, fixture, "?limit=100").await;
    let mut pages = 1;
    loop {
        seen.extend(
            schedules(&page)
                .iter()
                .map(|row| field(row, "schedule_id").to_owned()),
        );
        let Some(cursor) = page.get("next_cursor").and_then(serde_json::Value::as_str) else {
            return (seen, pages);
        };
        // As a browser escapes it.
        let cursor = cursor.replace(':', "%3A");
        let next = format!("?limit=100&starting_after={cursor}");
        page = read(router, fixture, &next).await;
        pages += 1;
    }
}

/// The fleet's own page carries the first page of its schedules, and the cursor
/// that goes on from it.
async fn assert_first_page_opens_the_fleet(
    router: &axum::Router,
    fixture: &Fixture,
    first: &serde_json::Value,
) {
    let fleet = fixture.collection().replace("/schedules", "");
    let opened = send(router, Method::GET, &fleet, Some(&fixture.token), "").await;
    assert_eq!(json_body(opened).await.get("schedules"), Some(first));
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
