//! Daemon-side `notify` refusal tests: unconnected workspace, wrong secret kind,
//! unconfigured platform app, vendor refusal without auto-forget, timeout, and
//! stale fencing token.

use af_core::error_code;
use af_providers::notify::NotifyFailure;
use afd_db::test_util::mint_id;
use afd_vault::Kind;
use serde_json::json;

use super::notify::NotifyScenario;
use crate::support::Fixtures;

#[tokio::test]
async fn integration_notify_refuses_an_unconnected_workspace() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_app(&fixtures).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "No connection");

    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("not connected")
            .code(),
        error_code::NOTIFY_NOT_CONNECTED
    );
    assert_eq!(scenario.notifier.sent().len(), 0);

    // A custom_secret named "pushover" is NOT a connection and must also be refused.
    fixtures
        .store_secret_kind(
            &scenario.live.workspace,
            "pushover",
            Kind::CustomSecret,
            &json!({"token": "wrong", "host": "api.pushover.net"}),
        )
        .await;
    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("wrong kind")
            .code(),
        error_code::NOTIFY_NOT_CONNECTED
    );
    assert_eq!(scenario.notifier.sent().len(), 0);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_refuses_without_the_platform_app() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_connection(&fixtures).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "No app");

    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("unconfigured")
            .code(),
        error_code::NOTIFY_UNCONFIGURED
    );
    assert_eq!(scenario.notifier.sent().len(), 0);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_vendor_refusal_preserves_connection_and_maps_deadline() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(
        &fixtures,
        vec![
            Err(NotifyFailure::VendorRefused {
                status: 400,
                detail: "user key invalid".to_owned(),
            }),
            Err(NotifyFailure::DeadlineExceeded),
        ],
    )
    .await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "Alert");

    let refused = scenario
        .plane
        .notify(&standing, &req)
        .await
        .expect_err("vendor 4xx");
    assert_eq!(refused.code(), error_code::NOTIFY_VENDOR_REFUSED);
    assert!(
        refused
            .notify_failure()
            .expect("notify failure")
            .detail()
            .contains("HTTP 400")
    );
    // Connection is NOT auto-forgotten on 4xx send failure.
    let tenant = fixtures.tenant_of(&scenario.live.workspace).await;
    let still_present = scenario
        .plane
        .vault
        .tenant_load_with_kind(&tenant, "pushover")
        .await
        .expect("vault read");
    assert!(
        still_present.is_some(),
        "4xx must not auto-forget connection"
    );

    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("deadline")
            .code(),
        error_code::NOTIFY_DEADLINE_EXCEEDED
    );
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_refuses_a_stale_fence() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;

    let stale = scenario
        .plane
        .standing(
            &scenario.live.ready.runner,
            scenario.live.run_id(),
            scenario.fence + 1,
        )
        .await
        .expect_err("stale fence refused");
    assert_eq!(stale.code(), error_code::RUN_STALE_FENCING_TOKEN);
    assert_eq!(scenario.notifier.sent().len(), 0);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_handles_corrupt_bags_missing_admin_invalid_credential_and_readiness() {
    let fixtures = Fixtures::create().await;
    let scenario =
        NotifyScenario::new(&fixtures, vec![Err(NotifyFailure::InvalidCredential)]).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "Edge checks");
    let app_name = afd_vault::SecretName::parse("app-pushover").expect("app name");
    let conn_name = afd_vault::SecretName::parse("pushover").expect("conn name");

    // 1. No platform admin workspace configured -> NOTIFY_UNCONFIGURED.
    let mut no_admin = fixtures.plane();
    no_admin.runs = no_admin.runs.with_web_workspace(None);
    assert_eq!(
        no_admin
            .notify(&standing, &req)
            .await
            .expect_err("no admin workspace")
            .code(),
        error_code::NOTIFY_UNCONFIGURED
    );

    // 2. Wrong kind on app-pushover -> NOTIFY_UNCONFIGURED.
    fixtures
        .store_secret_kind(
            &scenario.admin,
            "app-pushover",
            Kind::CustomSecret,
            &json!({"token": "demo-tok", "host": "api.pushover.net"}),
        )
        .await;
    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("wrong app-pushover kind")
            .code(),
        error_code::NOTIFY_UNCONFIGURED
    );

    // 3. Invalid subscription_code inside app-pushover platform_key -> NOTIFY_UNCONFIGURED.
    scenario
        .plane
        .vault
        .directory()
        .delete(&scenario.admin, &app_name)
        .await
        .expect("delete old app");
    fixtures
        .store_secret_kind(
            &scenario.admin,
            "app-pushover",
            Kind::PlatformKey,
            &json!({"token": "demo-tok", "subscription_code": "bad/code"}),
        )
        .await;
    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("invalid subscription code")
            .code(),
        error_code::NOTIFY_UNCONFIGURED
    );

    // 4. Valid app-pushover + wrong integration inside pushover connection -> NOTIFY_NOT_CONNECTED.
    scenario
        .plane
        .vault
        .directory()
        .delete(&scenario.admin, &app_name)
        .await
        .expect("delete bad app");
    fixtures
        .store_secret_kind(
            &scenario.admin,
            "app-pushover",
            Kind::PlatformKey,
            &json!({"token": "demo-tok", "subscription_code": "sub-ok-1"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            &scenario.live.workspace,
            "pushover",
            Kind::Connection,
            &json!({"integration": "slack", "user_key": "test-wrong-key"}),
        )
        .await;
    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("wrong integration in connection bag")
            .code(),
        error_code::NOTIFY_NOT_CONNECTED
    );

    assert_readiness_and_invalid_credential(&fixtures, &scenario, &standing, &req, &conn_name)
        .await;
    fixtures.cleanup().await;
}

async fn assert_readiness_and_invalid_credential(
    fixtures: &Fixtures,
    scenario: &NotifyScenario,
    standing: &afd_fleet::run::Standing,
    req: &af_wire::notify::NotifyRequest<'_>,
    conn_name: &afd_vault::SecretName,
) {
    let mut ready_plane = fixtures.plane();
    ready_plane.runs = ready_plane
        .runs
        .with_web_workspace(Some(scenario.admin.clone()));
    let corrupt_ready = super::ready_with_request(fixtures, super::REQUEST_JSON).await;
    let _corrupt_default =
        super::seed::seed_provider_resolution(fixtures, &corrupt_ready.fleet).await;
    let corrupt_ws = super::seed::workspace_of(fixtures, &corrupt_ready.fleet).await;
    fixtures
        .store_secret_kind(
            &corrupt_ws,
            "pushover",
            Kind::Connection,
            &json!({"integration": "slack", "user_key": "test-wrong-key"}),
        )
        .await;
    let corrupt_acq = super::assign(fixtures, &corrupt_ready).await;
    let corrupt_payload = ready_plane
        .assign_selected(corrupt_acq, &corrupt_ready.runner, fixtures.enrolled_at())
        .await
        .expect("assign corrupt")
        .expect("payload");
    let corrupt_tools = corrupt_payload
        .pointer("/policy/tools")
        .and_then(serde_json::Value::as_array)
        .expect("tools");
    assert!(!corrupt_tools.iter().any(|t| t == "notify"));

    let valid_ready = super::ready_with_request(fixtures, super::REQUEST_JSON).await;
    let _valid_default = super::seed::seed_provider_resolution(fixtures, &valid_ready.fleet).await;
    let valid_ws = super::seed::workspace_of(fixtures, &valid_ready.fleet).await;
    fixtures
        .store_secret_kind(
            &valid_ws,
            "pushover",
            Kind::Connection,
            &json!({"integration": "pushover", "user_key": "test-valid-key"}),
        )
        .await;
    let valid_acq = super::assign(fixtures, &valid_ready).await;
    let valid_payload = ready_plane
        .assign_selected(valid_acq, &valid_ready.runner, fixtures.enrolled_at())
        .await
        .expect("assign valid")
        .expect("payload");
    let valid_tools = valid_payload
        .pointer("/policy/tools")
        .and_then(serde_json::Value::as_array)
        .expect("tools");
    assert!(valid_tools.iter().any(|t| t == "notify"));

    scenario
        .plane
        .vault
        .directory()
        .delete(&scenario.live.workspace, conn_name)
        .await
        .expect("delete bad conn");
    fixtures
        .store_secret_kind(
            &scenario.live.workspace,
            "pushover",
            Kind::Connection,
            &json!({"integration": "pushover", "user_key": "test-valid-key"}),
        )
        .await;
    assert_eq!(
        scenario
            .plane
            .notify(standing, req)
            .await
            .expect_err("invalid credential")
            .code(),
        error_code::NOTIFY_UNCONFIGURED
    );
}
