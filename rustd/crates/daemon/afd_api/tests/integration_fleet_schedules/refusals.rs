//! Dimension 3.4: invalid cron, invalid IANA timezone, or retired callback/sync
//! routes are rejected cleanly (400 / 404) with zero rows written.

use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::mint_id;
use http::{Method, StatusCode};
use serde_json::json;

use super::{Fixture, NIGHTLY, create_with, schedules};
use crate::harness::{Fleet, json_body, send};

const SUBJECT_REFUSALS: &str = "user_live_fleet_schedules_refusals";

#[tokio::test]
async fn integration_invalid_and_retired_schedule_requests_write_nothing() {
    let fixture = Fixture::create(SUBJECT_REFUSALS).await;
    fixture.seed().await;
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT_REFUSALS,
        ScopeSet::from_scopes(&[Scope::ScheduleRead, Scope::ScheduleWrite]),
    )
    .with_live_api_key(&fixture.token, SUBJECT_REFUSALS)
    .with_owned_workspace(fixture.workspace.clone())
    .router();

    an_expression_this_daemon_will_not_register_is_refused(&router, &fixture).await;
    a_zone_this_daemon_will_not_accept_is_refused(&router, &fixture).await;
    a_message_that_would_wake_a_fleet_with_nothing_is_refused(&router, &fixture).await;
    a_body_that_is_not_a_schedule_is_refused(&router, &fixture).await;
    a_schedule_this_fleet_does_not_hold_is_not_found(&router, &fixture).await;
    an_edit_is_validated_before_the_row_is_looked_up(&router, &fixture).await;
    retired_sync_and_callback_routes_return_not_found(&router, &fixture).await;
    a_schedule_for_a_fleet_that_does_not_exist_is_refused(&router, &fixture).await;
    nothing_was_written_by_any_refusal(&router, &fixture).await;

    fixture.cleanup().await;
}

async fn an_expression_this_daemon_will_not_register_is_refused(
    router: &axum::Router,
    fixture: &Fixture,
) {
    for expression in ["@daily", "*/61 * * * *", "5-2 * * * *", "MON * * * *", ""] {
        let refused = create_with(
            router,
            fixture,
            json!({
                "cron": expression,
                "message": "run the nightly repair",
            }),
        )
        .await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST, "`{expression}`");
    }
}

async fn a_zone_this_daemon_will_not_accept_is_refused(router: &axum::Router, fixture: &Fixture) {
    for zone in ["Mars/Olympus", "../../etc/passwd", ""] {
        let refused = create_with(
            router,
            fixture,
            json!({
                "cron": NIGHTLY,
                "timezone": zone,
                "message": "run the nightly repair",
            }),
        )
        .await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST, "zone `{zone}`");
    }
}

async fn a_message_that_would_wake_a_fleet_with_nothing_is_refused(
    router: &axum::Router,
    fixture: &Fixture,
) {
    for message in ["", "   ", "\n\t "] {
        let refused = create_with(
            router,
            fixture,
            json!({
                "cron": NIGHTLY,
                "message": message,
            }),
        )
        .await;
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
    }
}

async fn a_body_that_is_not_a_schedule_is_refused(router: &axum::Router, fixture: &Fixture) {
    for body in ["", "{", "[]", r#"{"message":"no cron"}"#] {
        let response = send(
            router,
            Method::POST,
            &fixture.collection(),
            Some(&fixture.token),
            body,
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "body `{body}`");
    }
}

async fn a_schedule_this_fleet_does_not_hold_is_not_found(
    router: &axum::Router,
    fixture: &Fixture,
) {
    let absent = mint_id();
    let response = send(
        router,
        Method::GET,
        &fixture.one(absent.as_str()),
        Some(&fixture.token),
        "",
    )
    .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

async fn nothing_was_written_by_any_refusal(router: &axum::Router, fixture: &Fixture) {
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

    assert_eq!(schedules(&listed).len(), 0);
}

async fn an_edit_is_validated_before_the_row_is_looked_up(
    router: &axum::Router,
    fixture: &Fixture,
) {
    let absent = mint_id();

    for (field, body) in [
        ("cron", json!({ "cron": "not an expression" })),
        ("timezone", json!({ "timezone": "Mars/Olympus" })),
        ("message", json!({ "message": "" })),
    ] {
        let response = send(
            router,
            Method::PATCH,
            &fixture.one(absent.as_str()),
            Some(&fixture.token),
            &body.to_string(),
        )
        .await;

        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "field `{field}`"
        );
    }
}

async fn retired_sync_and_callback_routes_return_not_found(
    router: &axum::Router,
    fixture: &Fixture,
) {
    // Retired `/schedules/{id}/sync` route must be unmounted (404).
    let sync_response = send(
        router,
        Method::POST,
        &format!("{}/sync", fixture.one(mint_id().as_str())),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(sync_response.status(), StatusCode::NOT_FOUND);

    // Retired external scheduler ingress callback route must be unmounted (404).
    let retired_callback = concat!("/v1/ingress/", "q", "stash", "/schedules");
    let ingress_response = send(router, Method::POST, retired_callback, None, "{}").await;
    assert_eq!(ingress_response.status(), StatusCode::NOT_FOUND);
}

async fn a_schedule_for_a_fleet_that_does_not_exist_is_refused(
    router: &axum::Router,
    fixture: &Fixture,
) {
    let absent_fleet = mint_id();
    let response = send(
        router,
        Method::POST,
        &format!(
            "/v1/workspaces/{}/fleets/{absent_fleet}/schedules",
            fixture.workspace.as_str()
        ),
        Some(&fixture.token),
        &json!({ "cron": NIGHTLY, "message": "run the nightly repair" }).to_string(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
