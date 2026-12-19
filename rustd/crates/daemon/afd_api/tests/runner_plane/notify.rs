//! Runner notifications route (`POST /v1/runners/me/runs/{run_id}/notifications`):
//! authentication guard, strict input validation, and `ProblemResponse` mapping
//! for `UZ-CONN-010..014`.

use af_core::error_code::{self, ErrorCode};
use afd_auth::directory::Liveness;
use afd_fleet::run::notify::Failure;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::Value;

use super::{RUN_ID, RUNNER_TOKEN, TENANT_KEY};
use crate::harness::{Fleet, code_of, json_body, runner_id, send};

const ITEM_ID: &str = "01924f4e-0000-7000-8000-00000000c111";

fn notify_path() -> String {
    format!("/v1/runners/me/runs/{RUN_ID}/notifications")
}

fn valid_body() -> String {
    format!(
        r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"message":"Deploy done","priority":"normal"}}"#
    )
}

fn router_with_refusal(refusal: fn() -> afd_fleet::Error) -> Router {
    Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .with_run_refusal(refusal)
        .router()
}

#[tokio::test]
async fn notify_route_requires_runner_bearer_and_rejects_tenant_credentials() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();

    for bearer in [None, Some(TENANT_KEY)] {
        let reply = send(&router, Method::POST, &notify_path(), bearer, &valid_body()).await;
        assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            code_of(reply).await,
            error_code::RUN_INVALID_RUNNER_TOKEN.as_str()
        );
    }
}

#[tokio::test]
async fn notify_route_rejects_malformed_empty_nul_unknown_fields_and_bad_item_id() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();

    let bad_bodies: &[(&str, Option<&str>)] = &[
        ("{", None),
        (
            r#"{"fencing_token":7,"item_id":"01924f4e-0000-7000-8000-00000000c111","call_number":1,"message":""}"#,
            Some("message must be nonempty"),
        ),
        (
            r#"{"fencing_token":7,"item_id":"01924f4e-0000-7000-8000-00000000c111","call_number":1,"message":"hi","title":"a\u0000b"}"#,
            Some("title must hold no NUL"),
        ),
        (
            r#"{"fencing_token":7,"item_id":"01924f4e-0000-7000-8000-00000000c111","call_number":1,"message":"hi","token":"secret"}"#,
            None,
        ),
        (
            r#"{"fencing_token":7,"item_id":"not-a-uuid","call_number":1,"message":"hi"}"#,
            None,
        ),
    ];

    for &(body, expected_detail) in bad_bodies {
        let reply = send(
            &router,
            Method::POST,
            &notify_path(),
            Some(RUNNER_TOKEN),
            body,
        )
        .await;
        assert_eq!(reply.status(), StatusCode::BAD_REQUEST, "body: {body}");
        let problem = json_body(reply).await;
        assert_eq!(
            problem.get("error_code").and_then(Value::as_str),
            Some(error_code::INVALID_REQUEST.as_str())
        );
        if let Some(needle) = expected_detail {
            let detail = problem
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or_default();
            assert!(
                detail.contains(needle),
                "body `{body}` detail `{detail}` missing `{needle}`"
            );
        }
    }
}

type ProblemCase = (
    fn() -> afd_fleet::Error,
    StatusCode,
    ErrorCode,
    Option<&'static str>,
);

#[tokio::test]
async fn notify_route_renders_each_notify_problem_code_and_status() {
    let cases: &[ProblemCase] = &[
        (
            || Failure::NotConnected.into(),
            StatusCode::CONFLICT,
            error_code::NOTIFY_NOT_CONNECTED,
            None,
        ),
        (
            || Failure::Unconfigured.into(),
            StatusCode::SERVICE_UNAVAILABLE,
            error_code::NOTIFY_UNCONFIGURED,
            None,
        ),
        (
            || Failure::AllowanceExhausted.into(),
            StatusCode::TOO_MANY_REQUESTS,
            error_code::NOTIFY_ALLOWANCE_EXHAUSTED,
            None,
        ),
        (
            || {
                Failure::VendorRefused {
                    status: 400,
                    detail: "invalid user".to_owned(),
                }
                .into()
            },
            StatusCode::BAD_GATEWAY,
            error_code::NOTIFY_VENDOR_REFUSED,
            Some("HTTP 400"),
        ),
        (
            || Failure::DeadlineExceeded.into(),
            StatusCode::BAD_GATEWAY,
            error_code::NOTIFY_DEADLINE_EXCEEDED,
            None,
        ),
    ];

    for &(make_err, expected_status, expected_code, expected_detail) in cases {
        let router = router_with_refusal(make_err);
        let reply = send(
            &router,
            Method::POST,
            &notify_path(),
            Some(RUNNER_TOKEN),
            &valid_body(),
        )
        .await;
        assert_eq!(reply.status(), expected_status);
        let problem = json_body(reply).await;
        assert_eq!(
            problem.get("error_code").and_then(Value::as_str),
            Some(expected_code.as_str())
        );
        if expected_code == error_code::NOTIFY_NOT_CONNECTED {
            assert_eq!(
                problem.get("current_state").and_then(Value::as_str),
                Some("not_connected")
            );
        }
        if let Some(needle) = expected_detail {
            let detail = problem
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or_default();
            assert!(
                detail.contains(needle),
                "detail `{detail}` missing `{needle}`"
            );
        }
    }

    // Non-notify fleet errors fall through to Refusal::at(EVENT_FAILED).
    let stale_router = router_with_refusal(afd_fleet::Error::stale_fence);
    let stale = send(
        &stale_router,
        Method::POST,
        &notify_path(),
        Some(RUNNER_TOKEN),
        &valid_body(),
    )
    .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        code_of(stale).await,
        error_code::RUN_STALE_FENCING_TOKEN.as_str()
    );
}

#[derive(Debug)]
struct OkNotifier {
    calls: std::sync::atomic::AtomicUsize,
}

impl afd_fleet::run::notify::Vendor for OkNotifier {
    fn send<'a>(
        &'a self,
        _token: &'a af_crypto::secret::SecretString,
        _user_key: &'a af_crypto::secret::SecretString,
        _notification: afd_fleet::run::notify::OutboundNotification<'a>,
        _timeout: std::time::Duration,
    ) -> futures_util::future::BoxFuture<'a, Result<(), afd_fleet::run::notify::NotifyFailure>>
    {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(std::future::ready(Ok(())))
    }

    fn validate_user<'a>(
        &'a self,
        _token: &'a af_crypto::secret::SecretString,
        _user_key: &'a af_crypto::secret::SecretString,
        _timeout: std::time::Duration,
    ) -> futures_util::future::BoxFuture<'a, Result<bool, afd_fleet::run::notify::NotifyFailure>>
    {
        Box::pin(std::future::ready(Ok(true)))
    }
}

#[tokio::test]
async fn integration_notify_route_delivers_and_replays_once_per_turn() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use af_core::clock;
    use afd_auth::scope::ScopeSet;
    use afd_db::config::DbRole;
    use afd_db::test_util::{OwnedRows, TestDatabase, WorkspaceSeed, mint_id};
    use afd_vault::{Kind, SecretBody, SecretName};
    use serde_json::json;

    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let seeded = super::integration_subagents::seed_run(&database, &mut cleanup, now).await;

    let admin = mint_id();
    let mut conn = database.acquire().await.expect("pooled conn");
    WorkspaceSeed::new(&admin, &seeded.tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("admin workspace");
    drop(conn);

    let notifier = Arc::new(OkNotifier {
        calls: AtomicUsize::new(0),
    });
    let base = Fleet::live(database.clone(), "runner_notify_live", ScopeSet::EMPTY).at(now);
    let mut service = base.native_run_service(database.clone());
    let app_raw = serde_json::value::RawValue::from_string(
        json!({"token": "demo-app-tok", "subscription_code": "sub-live-1"}).to_string(),
    )
    .expect("raw");
    service
        .vault
        .create(
            &admin,
            &SecretName::parse("app-pushover").expect("name"),
            &SecretBody::parse(&app_raw, Kind::PlatformKey).expect("body"),
            now,
        )
        .await
        .expect("seed app-pushover");
    let conn_raw = serde_json::value::RawValue::from_string(
        json!({"integration": "pushover", "user_key": "test-live-key"}).to_string(),
    )
    .expect("raw");
    service
        .vault
        .create(
            &seeded.workspace,
            &SecretName::parse("pushover").expect("name"),
            &SecretBody::parse(&conn_raw, Kind::Connection).expect("body"),
            now,
        )
        .await
        .expect("seed pushover");
    service.runs = service
        .runs
        .with_web_workspace(Some(admin))
        .with_notifier(Arc::clone(&notifier) as Arc<dyn afd_fleet::run::notify::Vendor>);
    let router = base.with_live_run_service(service).router();

    let path = format!("/v1/runners/me/runs/{}/notifications", seeded.run_id);
    let item_id = mint_id();
    let body = json!({
        "fencing_token": seeded.fence,
        "item_id": item_id.as_str(),
        "call_number": 1,
        "message": "Live route check",
        "title": "Ops",
        "priority": "high"
    })
    .to_string();

    let first = send(&router, Method::POST, &path, Some(&seeded.token), &body).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(json_body(first).await, json!({"delivered": true}));
    assert_eq!(notifier.calls.load(Ordering::SeqCst), 1);

    let replay = send(&router, Method::POST, &path, Some(&seeded.token), &body).await;
    assert_eq!(replay.status(), StatusCode::OK);
    assert_eq!(json_body(replay).await, json!({"delivered": true}));
    assert_eq!(notifier.calls.load(Ordering::SeqCst), 1);

    cleanup.finish().await.expect("cleanup");
}
