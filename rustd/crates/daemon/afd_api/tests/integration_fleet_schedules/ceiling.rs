//! Dimension 3.3: schedule caps return HTTP 409 `UZ-SCHED-009` / `UZ-SCHED-003`
//! and fleet delete cascades all `fleet.schedules` and `loops.timers` cleanly.

use af_core::error_code;
use afd_api_tenant::services::TenantPlane as _;
use afd_auth::scope::{Scope, ScopeSet};
use afd_cron::{NewSchedule, Refused, ScheduleCaps, Source};
use afd_http::services::FleetSchedules as _;
use http::{Method, StatusCode};
use serde_json::json;

use super::{Fixture, NIGHTLY, create_with, field, schedules};
use crate::harness::{Fleet, json_body, send, send_with_headers};

const SUBJECT_CAPS: &str = "user_live_fleet_schedules_caps_and_cascade";

#[tokio::test]
async fn integration_schedule_caps_and_fleet_delete_cascade() {
    let fixture = Fixture::create(SUBJECT_CAPS).await;
    fixture.seed().await;
    let caps = ScheduleCaps::new(2, 4).expect("valid test caps");

    // 1. Exceed fleet-authored cap (2) -> Refused::FleetCapReached (HTTP 409 UZ-SCHED-009).
    fixture.fill_schedules_with_source(2, "fleet").await;
    let services = Fleet::live(
        fixture.database.clone(),
        SUBJECT_CAPS,
        ScopeSet::from_scopes(&[
            Scope::FleetRead,
            Scope::FleetAdmin,
            Scope::ScheduleRead,
            Scope::ScheduleWrite,
        ]),
    )
    .with_live_api_key(&fixture.token, SUBJECT_CAPS)
    .with_owned_workspace(fixture.workspace.clone())
    .with_schedule_caps(fixture.database.clone(), caps);

    let fleet_cap = services
        .schedules()
        .create(
            &fixture.workspace,
            NewSchedule {
                fleet: &fixture.fleet,
                source: Source::Fleet,
                cron: NIGHTLY,
                timezone: "UTC",
                message: "third fleet-authored schedule",
                once: false,
                exact_timing: false,
                max_iterations: None,
                daemon: true,
            },
            jiff::Timestamp::now(),
        )
        .await
        .expect("db answers")
        .expect_err("fleet-authored cap refuses");
    assert_eq!(fleet_cap, Refused::FleetCapReached);
    assert_eq!(fleet_cap.code(), error_code::SCHEDULE_CAP_REACHED);

    let router = services.router();

    // 2. API schedules still fit up to total cap (4), then the 5th returns HTTP 409 UZ-SCHED-003.
    for msg in ["api schedule 3", "api schedule 4"] {
        let (status, body) = create_with(
            &router,
            &fixture,
            json!({ "cron": NIGHTLY, "message": msg }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let (status, refused) = create_with(
        &router,
        &fixture,
        json!({ "cron": NIGHTLY, "message": "fifth total schedule" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        field(&refused, "error_code"),
        error_code::SCHEDULE_LIMIT_REACHED.as_str()
    );
    assert_eq!(field(&refused, "current_state"), "at_capacity");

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
    assert_eq!(schedules(&listed).len(), 4);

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
