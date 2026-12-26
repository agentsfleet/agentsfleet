//! Pushover subscription connector edge cases: forged/reused state, unsubscribe
//! precedence, disconnect, and missing/incomplete platform app refusals.

use af_core::error_code;
use afd_connector::Provider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{
    APP_TOKEN, FakePushover, USER_KEY, catalogue_entry, seed_pushover_app, start_pushover_url,
    state_from_subscribe_url,
};
use crate::harness::{code_of, send};
use crate::integration_connector_callback::fixture::Fixture;

#[tokio::test]
async fn integration_pushover_return_refuses_a_forged_or_reused_state() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let owner_router = vendor.router(&fixture, &fixture.subject);
    let bystander_router = vendor.router(&fixture, &fixture.bystander);
    let body = json!({"pushover_user_key": USER_KEY}).to_string();

    let no_state = send(
        &owner_router,
        Method::POST,
        "/v1/connectors/pushover/callback",
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(no_state.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        code_of(no_state).await,
        error_code::INVALID_REQUEST.as_str()
    );

    let forged = send(
        &owner_router,
        Method::POST,
        "/v1/connectors/pushover/callback?state=forged.sig",
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(
        code_of(forged).await,
        error_code::CONNECTOR_STATE_INVALID.as_str()
    );

    let state = state_from_subscribe_url(&start_pushover_url(&owner_router, &fixture).await);
    let callback = format!("/v1/connectors/pushover/callback?state={state}");
    let foreign = send(
        &bystander_router,
        Method::POST,
        &callback,
        Some(&fixture.bystander_token),
        &body,
    )
    .await;
    assert_eq!(
        code_of(foreign).await,
        error_code::CONNECTOR_STATE_INVALID.as_str()
    );
    assert_eq!(vendor.calls(), 0);
    assert!(fixture.grant(Provider::Pushover).await.is_none());

    let first = send(
        &owner_router,
        Method::POST,
        &callback,
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(first.status(), StatusCode::FOUND);
    let replay = send(
        &owner_router,
        Method::POST,
        &callback,
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(
        code_of(replay).await,
        error_code::CONNECTOR_STATE_INVALID.as_str()
    );
    assert_eq!(vendor.calls(), 1);

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_unsubscribe_and_disconnect_forget_the_connection() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);
    let body = json!({"pushover_user_key": USER_KEY}).to_string();

    let s1 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    assert_eq!(
        send(
            &router,
            Method::POST,
            &format!("/v1/connectors/pushover/callback?state={s1}"),
            Some(&fixture.token),
            &body
        )
        .await
        .status(),
        StatusCode::FOUND
    );
    assert!(fixture.grant(Provider::Pushover).await.is_some());

    // Unsubscribe return with no user_key takes precedence and disconnects.
    let s2 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let unsub = send(
        &router,
        Method::POST,
        &format!("/v1/connectors/pushover/callback?state={s2}"),
        Some(&fixture.token),
        r#"{"pushover_unsubscribed":true}"#,
    )
    .await;
    assert_eq!(unsub.status(), StatusCode::FOUND);
    assert!(fixture.grant(Provider::Pushover).await.is_none());
    assert_eq!(
        catalogue_entry(&router, &fixture)
            .await
            .get("connected")
            .and_then(Value::as_bool),
        Some(false)
    );

    // Reconnect and remove via DELETE /connectors/pushover.
    let s3 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    assert_eq!(
        send(
            &router,
            Method::POST,
            &format!("/v1/connectors/pushover/callback?state={s3}"),
            Some(&fixture.token),
            &body
        )
        .await
        .status(),
        StatusCode::FOUND
    );
    let disconnect_path = format!(
        "/v1/tenants/me/connectors/pushover?workspace_id={}",
        fixture.workspace.as_str()
    );
    assert_eq!(
        send(
            &router,
            Method::DELETE,
            &disconnect_path,
            Some(&fixture.token),
            ""
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert!(fixture.grant(Provider::Pushover).await.is_none());

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_connect_needs_the_platform_app() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);
    let connect_path = format!(
        "/v1/tenants/me/connectors/pushover/connect?workspace_id={}",
        fixture.workspace.as_str()
    );

    assert_eq!(
        catalogue_entry(&router, &fixture)
            .await
            .get("configured")
            .and_then(Value::as_bool),
        Some(false)
    );
    let refused = send(
        &router,
        Method::POST,
        &connect_path,
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(
        code_of(refused).await,
        error_code::CONNECTOR_NOT_CONFIGURED.as_str()
    );

    // Incomplete app-pushover (missing subscription_code) -> still configured: false.
    fixture
        .seal(
            &Provider::Pushover.app_key(),
            &json!({"token": APP_TOKEN}).to_string(),
        )
        .await;
    assert_eq!(
        catalogue_entry(&router, &fixture)
            .await
            .get("configured")
            .and_then(Value::as_bool),
        Some(false)
    );
    let refused_incomplete = send(
        &router,
        Method::POST,
        &connect_path,
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(
        code_of(refused_incomplete).await,
        error_code::CONNECTOR_NOT_CONFIGURED.as_str()
    );

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_callback_validates_body_and_accepts_query_unsubscribe() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);

    let bad_json = send(
        &router,
        Method::POST,
        "/v1/connectors/pushover/callback?state=ignored",
        Some(&fixture.token),
        "{not-json",
    )
    .await;
    assert_eq!(bad_json.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        code_of(bad_json).await,
        error_code::INVALID_REQUEST.as_str()
    );

    let missing_key = send(
        &router,
        Method::POST,
        "/v1/connectors/pushover/callback?state=ignored",
        Some(&fixture.token),
        "{}",
    )
    .await;
    assert_eq!(missing_key.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        code_of(missing_key).await,
        error_code::INVALID_REQUEST.as_str()
    );

    // Empty body with `pushover_unsubscribed=1` in query disconnects cleanly.
    let s1 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let unsub = send(
        &router,
        Method::POST,
        &format!("/v1/connectors/pushover/callback?state={s1}&pushover_unsubscribed=1"),
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(unsub.status(), StatusCode::FOUND);

    // Blank user key -> INVALID_REQUEST at callback parse.
    let s2 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let bad_key = send(
        &router,
        Method::POST,
        &format!("/v1/connectors/pushover/callback?state={s2}"),
        Some(&fixture.token),
        r#"{"pushover_user_key":"   "}"#,
    )
    .await;
    assert_eq!(bad_key.status(), StatusCode::BAD_REQUEST);
    assert_eq!(code_of(bad_key).await, error_code::INVALID_REQUEST.as_str());

    // Pushover rejects user key (`status: 0`) -> exchange_unreadable (`complete.rs:178`).
    let reject_vendor = FakePushover::start(StatusCode::OK, json!({"status": 0})).await;
    let reject_router = reject_vendor.router(&fixture, &fixture.subject);
    let s3 = state_from_subscribe_url(&start_pushover_url(&reject_router, &fixture).await);
    let rejected = send(
        &reject_router,
        Method::POST,
        &format!("/v1/connectors/pushover/callback?state={s3}"),
        Some(&fixture.token),
        &json!({"pushover_user_key": USER_KEY}).to_string(),
    )
    .await;
    assert_eq!(
        code_of(rejected).await,
        error_code::CONNECTOR_OAUTH_EXCHANGE_FAILED.as_str()
    );
    reject_vendor.close();

    // Missing platform app at callback time -> Landed::NotConfigured (`complete.rs:167`).
    let s4 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let mut conn = fixture.database.acquire().await.expect("db conn");
    sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1::uuid AND key_name = $2")
        .bind(fixture.admin_workspace())
        .bind(Provider::Pushover.app_key())
        .execute(&mut *conn)
        .await
        .expect("delete app-pushover");
    drop(conn);
    let missing_app = send(
        &router,
        Method::POST,
        &format!("/v1/connectors/pushover/callback?state={s4}"),
        Some(&fixture.token),
        &json!({"pushover_user_key": USER_KEY}).to_string(),
    )
    .await;
    assert_eq!(
        code_of(missing_app).await,
        error_code::CONNECTOR_NOT_CONFIGURED.as_str()
    );

    vendor.close();
    fixture.cleanup().await;
}
