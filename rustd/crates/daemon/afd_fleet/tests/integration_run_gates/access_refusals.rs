//! What a run's `request_access` refuses, what is already covered by workspace
//! defaults, and what raises a restore card (including Slack & Pushover when
//! explicitly restricted on the fleet).

use super::access::{Live, SENTRY, answer, rows};
use super::*;

use af_core::error_code;
use afd_approval::{Decision, Requested};
use serde_json::json;

use crate::grants::GITHUB;

/// The code `asked` was refused with.
fn refused(asked: afd_fleet::Result<Requested>) -> Option<error_code::ErrorCode> {
    asked.err().map(|refusal| refusal.code())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_request_access_refuses_invalid_targets_without_writes() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;

    // 1. Secret the workspace vault does not hold.
    let no_secret = live.ask(&fixtures, SENTRY).await;
    assert_eq!(
        refused(no_secret),
        Some(error_code::FLEET_ACCESS_NAME_NOT_FOUND)
    );

    // 2. Integration the workspace never connected.
    let unconnected = live.ask(&fixtures, GITHUB).await;
    assert_eq!(
        refused(unconnected),
        Some(error_code::FLEET_PROVIDER_NOT_CONNECTED)
    );

    // 3. Secret stored without a readable host.
    let body = json!({"token": "fixture"});
    fixtures.store_secret(&live.workspace, SENTRY, &body).await;
    let hostless = live.ask(&fixtures, SENTRY).await;
    assert_eq!(refused(hostless), Some(error_code::INVALID_REQUEST));

    // 4. Workspace model key (`provider_key`).
    fixtures
        .store_secret_kind(
            &live.workspace,
            "openai",
            afd_vault::Kind::ProviderKey,
            &json!({"provider": "openai", "api_key": "sk-openai-fixture"}),
        )
        .await;
    let model_key = live.ask(&fixtures, "openai").await;
    assert!(
        model_key.is_err(),
        "request_access must refuse a provider_key model secret"
    );

    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (0, 0));
    fixtures.cleanup().await;
}

/// Connected workspace apps (`github`, `slack`, `pushover`) are covered by
/// default with zero approval cards, and raise a restore card when explicitly
/// restricted on the fleet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connected_apps_are_covered_by_default_and_restorable_when_restricted() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "slack",
            afd_vault::Kind::Connection,
            &json!({"provider": "slack", "bot_token": "xoxb-fixture"}),
        )
        .await;

    // Unrestricted: Covered with zero cards or restrictions.
    for name in [GITHUB, "slack"] {
        let covered = live
            .ask(&fixtures, name)
            .await
            .expect("unrestricted app is covered");
        assert_eq!(covered, Requested::Covered, "{name}");
    }
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (0, 0));

    // Restricted Slack: raises a restore card, and Approve lifts it.
    fixtures.restrict_vault(&live.ready.fleet, "slack").await;
    let raised = live
        .ask(&fixtures, "slack")
        .await
        .expect("restricted slack raises a restore card");
    let Requested::Raised { gate, .. } = raised else {
        unreachable!("expected restore card for restricted slack: {raised:?}");
    };
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    let after = live
        .ask(&fixtures, "slack")
        .await
        .expect("after approve, slack is covered again");
    assert_eq!(after, Requested::Covered);
    fixtures.cleanup().await;
}
