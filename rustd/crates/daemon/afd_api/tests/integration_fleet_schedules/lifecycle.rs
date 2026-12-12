//! The lifecycle case: create, read, edit, resume, create again, and delete,
//! in order, against one fleet over native PostgreSQL schedules and timers.

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Fixture, NIGHTLY, create_with, field, schedules};
use crate::harness::{Fleet, json_body, send, send_with_headers};

const SUBJECT_LIFECYCLE: &str = "user_live_fleet_schedules_lifecycle";

#[tokio::test]
async fn the_schedules_surface_completes_its_real_lifecycle() {
    let fixture = Fixture::create(SUBJECT_LIFECYCLE).await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT_LIFECYCLE,
        ScopeSet::from_scopes(&[Scope::ScheduleRead, Scope::ScheduleWrite]),
    )
    .with_live_api_key(&fixture.token, SUBJECT_LIFECYCLE)
    .with_owned_workspace(fixture.workspace.clone())
    .router();

    a_new_fleet_has_no_schedules(&router, &fixture).await;
    let created = a_create_saves_the_row_and_arms_its_timer(&router, &fixture).await;
    the_created_schedule_is_readable_and_listed(&router, &fixture, &created).await;
    a_partial_edit_leaves_the_untouched_fields_alone(&router, &fixture, &created).await;
    an_unpause_is_the_same_verb_carrying_the_other_intent(&router, &fixture, &created).await;
    a_second_create_in_the_same_instant_is_a_second_schedule(&router, &fixture, &created).await;
    a_delete_removes_the_row_and_its_timer(&router, &fixture, &created).await;

    fixture.cleanup().await;
}

async fn a_new_fleet_has_no_schedules(router: &axum::Router, fixture: &Fixture) {
    let response = send(
        router,
        Method::GET,
        &fixture.collection(),
        Some(&fixture.token),
        "",
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    let document = json_body(response).await;
    assert_eq!(schedules(&document).len(), 0);
}

async fn a_create_saves_the_row_and_arms_its_timer(
    router: &axum::Router,
    fixture: &Fixture,
) -> String {
    let response = send(
        router,
        Method::POST,
        &fixture.collection(),
        Some(&fixture.token),
        &json!({ "cron": NIGHTLY, "message": "run the nightly repair" }).to_string(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::CREATED);
    let document = json_body(response).await;

    assert_eq!(field(&document, "cron"), NIGHTLY);
    assert_eq!(field(&document, "timezone"), "UTC");
    assert_eq!(field(&document, "status"), "active");
    assert_eq!(field(&document, "run_state"), "scheduled");
    assert!(document.get("next_run_at").is_some_and(Value::is_string));
    assert!(document.get("sync").is_none());
    assert!(document.get("last_error").is_none());

    field(&document, "schedule_id").to_owned()
}

async fn the_created_schedule_is_readable_and_listed(
    router: &axum::Router,
    fixture: &Fixture,
    schedule: &str,
) {
    let response = send(
        router,
        Method::GET,
        &fixture.one(schedule),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let document = json_body(response).await;
    assert_eq!(field(&document, "schedule_id"), schedule);
    assert_eq!(field(&document, "fleet_id"), fixture.fleet.as_str());

    let listed = json_body(
        send(
            router,
            Method::GET,
            &fixture.collection(),
            Some(&fixture.token),
            "",
        )
        .await,
    )
    .await;
    let rows = schedules(&listed);
    assert_eq!(rows.len(), 1);
    let only = rows
        .first()
        .expect("the page carries the one row asserted above");
    assert_eq!(field(only, "schedule_id"), schedule);
}

async fn edit(
    router: &axum::Router,
    fixture: &Fixture,
    schedule: &str,
    patch: &Value,
) -> axum::response::Response {
    let current = json_body(
        send(
            router,
            Method::GET,
            &fixture.one(schedule),
            Some(&fixture.token),
            "",
        )
        .await,
    )
    .await;
    send_with_headers(
        router,
        Method::PATCH,
        &fixture.one(schedule),
        Some(&fixture.token),
        &patch.to_string(),
        &[(http::header::IF_MATCH, field(&current, "etag"))],
    )
    .await
}

async fn a_partial_edit_leaves_the_untouched_fields_alone(
    router: &axum::Router,
    fixture: &Fixture,
    schedule: &str,
) {
    let response = edit(router, fixture, schedule, &json!({ "status": "paused" })).await;

    assert_eq!(response.status(), StatusCode::OK);
    let document = json_body(response).await;
    assert_eq!(field(&document, "status"), "paused");
    assert_eq!(field(&document, "run_state"), "paused");
    assert_eq!(field(&document, "cron"), NIGHTLY);
    assert_eq!(field(&document, "message"), "run the nightly repair");
}

async fn an_unpause_is_the_same_verb_carrying_the_other_intent(
    router: &axum::Router,
    fixture: &Fixture,
    schedule: &str,
) {
    let response = edit(router, fixture, schedule, &json!({ "status": "active" })).await;

    assert_eq!(response.status(), StatusCode::OK);
    let document = json_body(response).await;
    assert_eq!(field(&document, "status"), "active");
    assert_eq!(field(&document, "run_state"), "scheduled");
}

async fn a_second_create_in_the_same_instant_is_a_second_schedule(
    router: &axum::Router,
    fixture: &Fixture,
    first: &str,
) {
    let (status, second) = create_with(
        router,
        fixture,
        json!({ "cron": NIGHTLY, "message": "run the nightly repair" }),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_ne!(field(&second, "id"), first);
}

async fn a_delete_removes_the_row_and_its_timer(
    router: &axum::Router,
    fixture: &Fixture,
    schedule: &str,
) {
    let response = send(
        router,
        Method::DELETE,
        &fixture.one(schedule),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let after = send(
        router,
        Method::GET,
        &fixture.one(schedule),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(after.status(), StatusCode::NOT_FOUND);
}
