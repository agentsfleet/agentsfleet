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
    let still_present = scenario
        .plane
        .vault
        .load(
            &scenario.live.workspace,
            &afd_vault::SecretName::parse("pushover").expect("name"),
        )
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
