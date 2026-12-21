//! Runner messages route (`POST /v1/runners/me/runs/{run_id}/messages`):
//! authentication guard, strict text & channel validation, and `ProblemResponse`
//! mapping including `current_state` on every 409 conflict.

use af_core::error_code::{self, ErrorCode};
use afd_auth::directory::Liveness;
use afd_fleet::run::refusal::FleetRefusal;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::Value;

use super::{RUN_ID, RUNNER_TOKEN, TENANT_KEY};
use crate::harness::{Fleet, code_of, json_body, runner_id, send};

const ITEM_ID: &str = "01924f4e-0000-7000-8000-00000000d111";

fn message_path() -> String {
    format!("/v1/runners/me/runs/{RUN_ID}/messages")
}

fn valid_body() -> String {
    format!(
        r##"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"Deploy done","channel":"#ops"}}"##
    )
}

fn router_with_refusal(refusal: fn() -> afd_fleet::Error) -> Router {
    Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .with_run_refusal(refusal)
        .router()
}

#[tokio::test]
async fn message_route_requires_runner_bearer_and_rejects_tenant_credentials() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();

    for bearer in [None, Some(TENANT_KEY)] {
        let reply = send(
            &router,
            Method::POST,
            &message_path(),
            bearer,
            &valid_body(),
        )
        .await;
        assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            code_of(reply).await,
            error_code::RUN_INVALID_RUNNER_TOKEN.as_str()
        );
    }
}

#[tokio::test]
async fn message_route_rejects_invalid_channel_with_dedicated_code_and_bad_text_with_req_001() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();

    let too_long = "a".repeat(82);
    let bad_channels = [
        format!(
            r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"hi","channel":""}}"#
        ),
        format!(
            r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"hi","channel":"   "}}"#
        ),
        format!(
            r##"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"hi","channel":"#bad space"}}"##
        ),
        format!(
            r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"hi","channel":"{too_long}"}}"#
        ),
    ];
    for body in &bad_channels {
        let reply = send(
            &router,
            Method::POST,
            &message_path(),
            Some(RUNNER_TOKEN),
            body,
        )
        .await;
        assert_eq!(reply.status(), StatusCode::BAD_REQUEST, "body: {body}");
        assert_eq!(
            code_of(reply).await,
            error_code::FLEET_CHANNEL_INVALID.as_str(),
            "body: {body}"
        );
    }

    let empty_text =
        format!(r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":""}}"#);
    let reply = send(
        &router,
        Method::POST,
        &message_path(),
        Some(RUNNER_TOKEN),
        &empty_text,
    )
    .await;
    assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
    let problem = json_body(reply).await;
    assert_eq!(
        problem.get("error_code").and_then(Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );
    assert!(
        problem
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("text must be nonempty")
    );
}

type RefusalCase = (
    fn() -> afd_fleet::Error,
    StatusCode,
    ErrorCode,
    Option<&'static str>,
);

#[tokio::test]
async fn message_route_renders_every_channel_refusal_code_status_and_current_state() {
    let cases: &[RefusalCase] = &[
        (
            || FleetRefusal::ChannelInvalid.into(),
            StatusCode::BAD_REQUEST,
            error_code::FLEET_CHANNEL_INVALID,
            None,
        ),
        (
            || FleetRefusal::ProviderNotConnected.into(),
            StatusCode::CONFLICT,
            error_code::FLEET_PROVIDER_NOT_CONNECTED,
            Some("provider_not_connected"),
        ),
        (
            || FleetRefusal::ChannelNotJoined.into(),
            StatusCode::CONFLICT,
            error_code::FLEET_CHANNEL_NOT_JOINED,
            Some("channel_not_joined"),
        ),
        (
            || FleetRefusal::SlackReconnectRequired.into(),
            StatusCode::CONFLICT,
            error_code::FLEET_SLACK_RECONNECT_REQUIRED,
            Some("slack_reconnect_required"),
        ),
        (
            || FleetRefusal::ChannelLookupUnavailable.into(),
            StatusCode::BAD_GATEWAY,
            error_code::CONNECTOR_VENDOR_DEADLINE,
            None,
        ),
        (
            afd_fleet::Error::stale_fence,
            StatusCode::CONFLICT,
            error_code::RUN_STALE_FENCING_TOKEN,
            Some("superseded"),
        ),
    ];

    for &(refusal, expected_status, expected_code, expected_state) in cases {
        let router = router_with_refusal(refusal);
        let reply = send(
            &router,
            Method::POST,
            &message_path(),
            Some(RUNNER_TOKEN),
            &valid_body(),
        )
        .await;
        assert_eq!(reply.status(), expected_status, "{expected_code:?}");
        let problem = json_body(reply).await;
        assert_eq!(
            problem.get("error_code").and_then(Value::as_str),
            Some(expected_code.as_str()),
            "{problem}"
        );
        assert_eq!(
            problem.get("current_state").and_then(Value::as_str),
            expected_state,
            "{problem}"
        );
    }
}
