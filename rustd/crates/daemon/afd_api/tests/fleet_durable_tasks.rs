//! Task reads prove authentication, paging and dependency failure at served URLs.
#![cfg(feature = "test-util")]

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};

use crate::harness::{Fleet, OWNED_WORKSPACE, code_of, send};

const FLEET: &str = "01924f4e-0000-7000-8000-00000000fee7";
const TASK: &str = "01924f4e-0000-7000-8000-00000000da71";

fn collection() -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/durable_tasks")
}

#[tokio::test]
async fn durable_task_reads_require_authentication_and_fleet_read_before_storage() {
    let token = format!("ak_{}", "cafe".repeat(16));
    let router = Fleet::new()
        .with_person(
            &token,
            "user_durable_task_reader",
            ScopeSet::from_scopes(&[Scope::ScheduleRead]),
        )
        .router();
    for path in [
        collection(),
        format!("{}/{TASK}", collection()),
        format!("{}/{TASK}/files", collection()),
        format!("{}/{TASK}/files/download?path=report.txt", collection()),
    ] {
        let anonymous = send(&router, Method::GET, &path, None, "").await;
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        let insufficient = send(&router, Method::GET, &path, Some(&token), "").await;
        assert_eq!(insufficient.status(), StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn durable_task_input_refusals_and_storage_outages_remain_distinct_and_bounded() {
    let token = format!("ak_{}", "face".repeat(16));
    let router = Fleet::new()
        .with_person(
            &token,
            "user_durable_task_reader",
            ScopeSet::from_scopes(&[Scope::FleetRead]),
        )
        .router();
    let collection = collection();
    let mut invalid = [
        "limit=0",
        "limit=101",
        "limit=NaN",
        "limit=%FF",
        "starting_after=broken",
        "starting_after=%FF",
    ]
    .map(|query| format!("{collection}?{query}"))
    .to_vec();
    invalid.push(format!("{collection}?starting_after={}", "a".repeat(1025)));
    invalid.push(format!("{collection}/not-a-task"));
    for cursor in [
        af_core::paging::Cursor::Text {
            value: "title".into(),
            id: TASK.into(),
        },
        af_core::paging::Cursor::Timestamp {
            at: jiff::Timestamp::UNIX_EPOCH,
            id: "not-a-task".into(),
        },
    ] {
        invalid.push(format!("{collection}?starting_after={cursor}"));
    }
    let outage = [
        (collection.clone(), error_code::INTERNAL_DB_UNAVAILABLE),
        (
            format!("{collection}/{TASK}"),
            error_code::INTERNAL_DB_UNAVAILABLE,
        ),
    ];
    assert_bounded_refusals_and_outages(&router, &token, &invalid, &outage).await;
}

#[tokio::test]
async fn durable_task_checkpoint_file_routes_bound_inputs_before_storage() {
    let token = format!("ak_{}", "fade".repeat(16));
    let router = Fleet::new()
        .with_person(
            &token,
            "user_durable_task_reader",
            ScopeSet::from_scopes(&[Scope::FleetRead]),
        )
        .router();
    let collection = collection();
    let invalid = vec![
        format!("{collection}/not-a-task/files"),
        format!("{collection}/{TASK}/files?limit=0"),
        format!("{collection}/{TASK}/files?limit=101"),
        format!("{collection}/{TASK}/files?limit=%FF"),
        format!("{collection}/{TASK}/files?starting_after=..%2Fescape"),
        format!("{collection}/{TASK}/files?starting_after=%FF"),
        format!("{collection}/not-a-task/files/download?path=report.txt"),
        format!("{collection}/{TASK}/files/download"),
        format!("{collection}/{TASK}/files/download?path="),
        format!("{collection}/{TASK}/files/download?path=%FF"),
        format!("{collection}/{TASK}/files/download?path=..%2Fescape"),
        format!("{collection}/{TASK}/files/download?path=%2Fetc%2Fpasswd"),
    ];
    let outage = [
        (
            format!("{collection}/{TASK}/files"),
            error_code::INTERNAL_DB_UNAVAILABLE,
        ),
        (
            format!("{collection}/{TASK}/files/download?path=report.txt"),
            error_code::DURABLE_TASK_STORAGE_UNAVAILABLE,
        ),
    ];
    assert_bounded_refusals_and_outages(&router, &token, &invalid, &outage).await;
}

async fn assert_bounded_refusals_and_outages(
    router: &axum::Router,
    token: &str,
    invalid: &[String],
    outages: &[(String, error_code::ErrorCode)],
) {
    let checked = async {
        for path in invalid {
            let response = send(router, Method::GET, path, Some(token), "").await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
            assert_eq!(
                code_of(response).await,
                error_code::INVALID_REQUEST.as_str()
            );
        }
        for (path, expected_code) in outages {
            let response = send(router, Method::GET, path, Some(token), "").await;
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "valid input reaches storage: {path}"
            );
            assert_eq!(code_of(response).await, expected_code.as_str(), "{path}");
        }
    };
    let completed = tokio::time::timeout(std::time::Duration::from_secs(5), checked).await;
    assert!(
        completed.is_ok(),
        "a missing datastore cannot leave a task read stuck"
    );
}

#[tokio::test]
async fn durable_task_controls_require_write_scope_and_a_bounded_conditional_request() {
    let token = format!("ak_{}", "fade".repeat(16));
    let reader = Fleet::new()
        .with_person(
            &token,
            "user_durable_task_reader",
            ScopeSet::from_scopes(&[Scope::FleetRead]),
        )
        .router();
    let writer = Fleet::new()
        .with_person(
            &token,
            "user_durable_task_writer",
            ScopeSet::from_scopes(&[Scope::FleetWrite]),
        )
        .router();
    let path = format!("{}/{TASK}", collection());
    let body = r#"{"state":"paused","expected_generation":1}"#;
    assert_eq!(
        send(&writer, Method::PATCH, &path, None, body)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&reader, Method::PATCH, &path, Some(&token), body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let missing = send(&writer, Method::PATCH, &path, Some(&token), body).await;
    assert_eq!(missing.status(), StatusCode::PRECONDITION_REQUIRED);
    assert_eq!(code_of(missing).await, "UZ-FLEET-003");
    malformed_controls(&writer, &token, &path, body).await;
}

async fn malformed_controls(writer: &axum::Router, token: &str, path: &str, body: &str) {
    for invalid in [
        r#"{"state":"done","expected_generation":1}"#,
        r#"{"state":"paused","expected_generation":0}"#,
        r#"{"state":"paused","expected_generation":1,"durable_task_id":"private"}"#,
        r#"{"state":"paused","state":"cancelled","expected_generation":1}"#,
    ] {
        assert_eq!(
            send(writer, Method::PATCH, path, Some(token), invalid)
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let oversized = " ".repeat(afd_http::handler::setup_input::TEXT_BODY_BYTES_MAX + 1);
    assert_eq!(
        send(writer, Method::PATCH, path, Some(token), &oversized)
            .await
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let unreachable = crate::harness::send_with_headers(
        writer,
        Method::PATCH,
        path,
        Some(token),
        body,
        &[(http::header::IF_MATCH, "\"current\"")],
    )
    .await;
    assert_eq!(unreachable.status(), StatusCode::SERVICE_UNAVAILABLE);
}
