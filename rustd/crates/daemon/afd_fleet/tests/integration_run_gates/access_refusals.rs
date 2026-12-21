//! What a run's access request is refused, and what the approved grant
//! already answers without asking a person.

use super::access::{Live, SENTRY, answer, rows};
use super::*;

use af_core::error_code;
use af_fleet_runtime::config::Access;
use afd_approval::{Decision, Requested};
use serde_json::{Value, json};

use crate::grants::GITHUB;

/// A GitHub scope over `org/app` at `access`.
fn app_scope(access: &str) -> Value {
    if access == "write" {
        json!({"repositories": ["org/app"], "access": "write", "base": "main"})
    } else {
        json!({"repositories": ["org/app"], "access": access})
    }
}

/// How far a GitHub mint under the live run reaches. The mint verb walks
/// past the grant gate to the exchange, which this deployment, holding no App,
/// answers as unconfigured; the binding it narrows the token to is the
/// approved scope it reads at the mint. `None` mints no repository.
async fn mint_reach(fixtures: &Fixtures, live: &Live) -> Option<Access> {
    let run = live.run_id();
    let fence = live.fencing_token();
    let request = crate::requests::mint(run.as_str(), fence, GITHUB);
    let refused = fixtures
        .plane()
        .mint(&live.ready.runner, &request, fixtures.enrolled_at())
        .await
        .expect_err("no App is configured to exchange with");
    assert_eq!(
        refused.code(),
        afd_fleet::Error::mint_unconfigured().code(),
        "the mint passed the grant gate"
    );
    let scope = fixtures
        .runs()
        .mint_scope(&live.ready.runner, &run, fence)
        .await
        .expect("the mint scope reads")
        .expect("the live run authorises a mint");
    scope.binding.map(|binding| binding.access())
}

/// The code `asked` was refused with.
fn refused(asked: afd_fleet::Result<Requested>) -> Option<error_code::ErrorCode> {
    asked.err().map(|refusal| refusal.code())
}

// Value: protects=unresolvable secrets, unconnected integrations, missing or
// malformed GitHub scopes, hostless secrets and workspace model keys are
// refused without writing a grant or card; fails_when=any invalid request
// writes a grant or card; seam=`RunService::request_access` over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_request_access_refuses_invalid_targets_without_writes() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;

    // 1. Secret the workspace vault does not hold.
    let no_secret = live.ask(&fixtures, SENTRY, None).await;
    assert_eq!(
        refused(no_secret),
        Some(error_code::FLEET_ACCESS_NAME_NOT_FOUND)
    );

    // 2. Integration the workspace never connected.
    let unconnected = live.ask(&fixtures, GITHUB, Some(app_scope("read"))).await;
    assert_eq!(
        refused(unconnected),
        Some(error_code::FLEET_PROVIDER_NOT_CONNECTED)
    );

    // 3. Connected GitHub with a missing or malformed scope.
    fixtures.connect_github(&live.workspace).await;
    let no_scope = live.ask(&fixtures, GITHUB, None).await;
    let bad_scope = live
        .ask(&fixtures, GITHUB, Some(json!({"repositories": "org/app"})))
        .await;
    assert_eq!(refused(no_scope), Some(error_code::INVALID_REQUEST));
    assert_eq!(refused(bad_scope), Some(error_code::INVALID_REQUEST));

    // 4. Secret stored without a readable host.
    let body = json!({"token": "fixture"});
    fixtures.store_secret(&live.workspace, SENTRY, &body).await;
    let hostless = live.ask(&fixtures, SENTRY, None).await;
    assert_eq!(refused(hostless), Some(error_code::INVALID_REQUEST));

    // 5. Workspace model key (`provider_key`).
    fixtures
        .store_secret_kind(
            &live.workspace,
            "openai",
            afd_vault::Kind::ProviderKey,
            &json!({"provider": "openai", "api_key": "sk-openai-fixture"}),
        )
        .await;
    let model_key = live.ask(&fixtures, "openai", None).await;
    assert!(
        model_key.is_err(),
        "request_access must refuse a provider_key model secret"
    );

    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (0, 0));
    fixtures.cleanup().await;
}

// Value: protects=connected daemon-managed integrations (such as Slack) return
// `UZ-AGT-030` instead of a generic bad-request error and write no grant/card;
// fails_when=request_access returns UZ-REQ-001 or writes a card;
// seam=`RunService::request_access` over live Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_request_access_refuses_daemon_managed_integration_with_dedicated_code() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "slack",
            afd_vault::Kind::Connection,
            &json!({"provider": "slack", "bot_token": "xoxb-fixture"}),
        )
        .await;
    let daemon_managed = live.ask(&fixtures, "slack", None).await;
    assert_eq!(
        refused(daemon_managed),
        Some(error_code::FLEET_ACCESS_DAEMON_MANAGED)
    );
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (0, 0));
    fixtures.cleanup().await;
}

// Value: protects=a request inside the approved GitHub scope is answered at
// once with no card; fails_when=a covered request asks a person again;
// seam=`RunService::request_access` over live Postgres, the grant approved.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_inside_the_approved_scope_needs_no_card() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    fixtures
        .approve_github(&live.ready.fleet, &app_scope("read"))
        .await;

    let asked = live
        .ask(&fixtures, GITHUB, Some(app_scope("read")))
        .await
        .expect("a covered request is answered");

    assert!(matches!(asked, Requested::Covered { .. }), "{asked:?}");
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 0));
    fixtures.cleanup().await;
}

// Value: protects=a wider GitHub request asks a person once, leaves the
// approved read scope in force so a mint reaches no write until Approve, and
// Approve moves the write into the scope the next mint reads; fails_when=the
// request overwrites the approved scope, raises no card, or the mint reads the
// requested scope; seam=`RunService::request_access`, the card's resolve and
// the mint's scope read over live Postgres; no_claim=the vendor exchange,
// which `afd_credential`'s GitHub suite proves narrows to the binding.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wider_github_request_keeps_the_old_scope_until_approved() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    fixtures
        .approve_github(&live.ready.fleet, &app_scope("read"))
        .await;

    let asked = live
        .ask(&fixtures, GITHUB, Some(app_scope("write")))
        .await
        .expect("a wider request is recorded");

    let gate = match asked {
        Requested::Raised { gate, .. } => Some(gate),
        Requested::Pending { .. } | Requested::Covered { .. } => None,
    }
    .expect("a wider request raises a card");
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (1, 1));
    assert_eq!(
        mint_reach(&fixtures, &live).await,
        Some(Access::Read),
        "a write mint is refused before Approve: the mint reaches read alone"
    );
    let (held, wanted): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT scope ->> 'access', requested_scope ->> 'access' \
           FROM connector.integration_grants WHERE fleet_id = $1 AND service = $2",
    )
    .bind(&live.ready.fleet)
    .bind(GITHUB)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("the fleet's GitHub grant");
    assert_eq!(
        (held.as_deref(), wanted.as_deref()),
        (Some("read"), Some("write"))
    );

    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    assert_eq!(
        mint_reach(&fixtures, &live).await,
        Some(Access::Write),
        "after Approve the same run's mint reaches write"
    );
    fixtures.cleanup().await;
}
