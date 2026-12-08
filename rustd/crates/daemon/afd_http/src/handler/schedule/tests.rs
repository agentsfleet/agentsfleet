//! The one rendering both schedule surfaces answer through.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it just rendered"
)]

use af_core::error_code::{self, ErrorCode};
use af_core::id::Uuid7;
use afd_cron::{DesiredStatus, Refused, Schedule, Source, validate};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use super::{checked, deleted_or, not_fleet_owned, not_found, refused, rendered, rendered_or};

/// What a fixture identifier must be.
const CANONICAL: &str = "a canonical UUIDv7";

/// When the fixture schedule was made and last written.
const MADE_AT: jiff::Timestamp = jiff::Timestamp::constant(1_700_000_000, 0);

/// A schedule a fleet made, as the native store hands it back.
fn schedule() -> Schedule {
    Schedule {
        schedule_id: Uuid7::parse("0199a0b0-0000-7000-8000-000000000001").expect(CANONICAL),
        fleet_id: Uuid7::parse("0199a0b0-0000-7000-8000-000000000002").expect(CANONICAL),
        source: Source::Fleet,
        cron: "0 9 * * 1".to_owned(),
        timezone: "Asia/Kolkata".to_owned(),
        message: "weekly check".to_owned(),
        once: true,
        exact_timing: false,
        max_iterations: None,
        daemon: true,
        desired_status: DesiredStatus::Active,
        resource_version: 1,
        created_at: MADE_AT,
        updated_at: MADE_AT,
        next_fire_at: None,
    }
}

/// A response's body, as JSON.
async fn body_of(response: Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body is readable");
    serde_json::from_slice(&bytes).expect("the body is JSON")
}

/// A refusal's registry code, read off its problem body.
async fn code_of(refusal: super::Refusal) -> String {
    let body = body_of(refusal.into_response()).await;
    body.get("error_code")
        .and_then(serde_json::Value::as_str)
        .expect("a problem names its code")
        .to_owned()
}

#[tokio::test]
async fn a_committed_row_answers_its_view_with_source_and_once() {
    let response = rendered(&schedule(), StatusCode::CREATED, MADE_AT);
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = body_of(response).await;
    assert_eq!(body["source"], "fleet");
    assert_eq!(body["once"], true);
    assert_eq!(body["exact_timing"], false);
    assert_eq!(body["daemon"], true);
    assert!(body.get("sync").is_none());
    assert!(body.get("last_error").is_none());
}

/// A recurring schedule names its next run in RFC 3339, read in its
/// own zone: Monday 09:00 in Kolkata is 03:30 UTC.
#[tokio::test]
async fn an_active_recurring_schedule_answers_its_next_run_and_words() {
    let weekly = Schedule {
        once: false,
        ..schedule()
    };
    let response = rendered(&weekly, StatusCode::OK, MADE_AT);
    let body = body_of(response).await;
    assert_eq!(body["run_state"], "scheduled");
    assert_eq!(body["next_run_at"], "2023-11-20T03:30:00Z");
    let words = body["description"]
        .as_str()
        .expect("a schedule always carries its description");
    assert!(
        words.ends_with(" (Asia/Kolkata)"),
        "the words name the zone the expression is read in: {words}"
    );
}

#[test]
fn deleted_or_answers_no_content_or_not_found() {
    let response = deleted_or(true).expect("deleted");
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let refusal = deleted_or(false).expect_err("absent");
    assert_eq!(refusal.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn no_row_is_not_found() {
    let refusal = rendered_or(None, StatusCode::OK, MADE_AT).expect_err("refused");
    assert_eq!(refusal.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        code_of(refusal).await,
        error_code::SCHEDULE_NOT_FOUND.as_str()
    );
    assert_eq!(not_found().status(), StatusCode::NOT_FOUND);
    let present = rendered_or(Some(&schedule()), StatusCode::OK, MADE_AT).expect("present");
    assert_eq!(present.status(), StatusCode::OK);
}

/// Each refused write answers the code its own table names, and every
/// conflict among them names the state that forbade it.
#[tokio::test]
async fn every_refused_create_answers_its_code() {
    let cases: [(Refused, ErrorCode, StatusCode, Option<&str>); 4] = [
        (
            Refused::NoSuchFleet,
            error_code::SCHEDULE_NOT_FOUND,
            StatusCode::NOT_FOUND,
            None,
        ),
        (
            Refused::TooMany,
            error_code::SCHEDULE_LIMIT_REACHED,
            StatusCode::CONFLICT,
            Some("at_capacity"),
        ),
        (
            Refused::FleetCapReached,
            error_code::SCHEDULE_CAP_REACHED,
            StatusCode::CONFLICT,
            Some("at_capacity"),
        ),
        (
            Refused::Unheld,
            error_code::RUN_STALE_FENCING_TOKEN,
            StatusCode::CONFLICT,
            Some("superseded"),
        ),
    ];
    for (refusal, code, status, state) in cases {
        let answered = refused(refusal);
        assert_eq!(answered.status(), status, "{refusal:?}");
        let body = body_of(answered.into_response()).await;
        assert_eq!(body["error_code"], code.as_str(), "{refusal:?}");
        assert_eq!(body["current_state"].as_str(), state, "{refusal:?}");
    }
}

#[tokio::test]
async fn a_person_s_schedule_is_forbidden_to_the_fleet() {
    let refusal = not_fleet_owned();
    assert_eq!(refusal.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code_of(refusal).await,
        error_code::SCHEDULE_NOT_FLEET_OWNED.as_str()
    );
}

/// The validator's refusals reach a caller as a bad request, each with the
/// sentence of the field it broke.
#[tokio::test]
async fn test_schedule_fields_validated() {
    let six_fields = checked(validate::Fields {
        expression: Some("* * * * * *"),
        ..validate::Fields::default()
    })
    .expect_err("a six-field expression is refused");
    let body = body_of(six_fields.into_response()).await;
    assert_eq!(body["error_code"], error_code::INVALID_REQUEST.as_str());
    assert_eq!(body["detail"], validate::DETAIL_INVALID_CRON);

    let unknown_zone = checked(validate::Fields {
        timezone: Some("Mars/Olympus"),
        ..validate::Fields::default()
    })
    .expect_err("an unknown zone is refused");
    assert_eq!(
        body_of(unknown_zone.into_response()).await["detail"],
        validate::DETAIL_INVALID_TIMEZONE
    );

    let over_cap = "m".repeat(validate::MAX_MESSAGE_LEN + 1);
    let too_long = checked(validate::Fields {
        message: Some(&over_cap),
        ..validate::Fields::default()
    })
    .expect_err("a message one byte over the cap is refused");
    assert_eq!(
        body_of(too_long.into_response()).await["detail"],
        validate::DETAIL_MESSAGE_TOO_LONG
    );

    let blank = checked(validate::Fields {
        message: Some(""),
        ..validate::Fields::default()
    })
    .expect_err("an empty message is refused");
    assert_eq!(
        body_of(blank.into_response()).await["detail"],
        validate::DETAIL_INVALID_MESSAGE
    );

    assert!(
        checked(validate::Fields::default()).is_ok(),
        "nothing named, nothing refused"
    );
}
