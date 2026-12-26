use std::time::Duration;

use af_core::error_code;
use af_core::test_util::trace::Capture;
use afd_db::test_util::unreachable_db;
use serde_json::json;

use super::{
    Answer, Counting, IN_AN_HOUR, INTEGRATION, NOW, ask, broker, stored, workspace, zoho_handle,
};
use crate::credential::broker::vendors::{EVENT_ADDRESS_UNREAD, EVENT_ADDRESS_UNUSABLE, usable};
use crate::credential::broker::{Ask, Exchanger as _, Vendors};
use crate::credential::github::GithubAccess;
use crate::credential::outcome::{NEVER_EXPIRES, Outcome, Retry};
use crate::credential::platform::{GithubApp, OauthApp, Platform};
use crate::secrets::connector::{Connectors as _, Registry};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handle_naming_nothing_this_registry_carries_is_its_own_answer() {
    let vendor = Counting::new(Answer::Token { rotates: false }, Duration::ZERO);
    let broker = broker(&vendor);
    let workspace = workspace();

    for unknown in [
        json!({INTEGRATION: "githubb"}),
        json!({"api_token": "no integration field"}),
        json!(["not an object"]),
    ] {
        let outcome = broker
            .mint(ask(&workspace, &unknown, GithubAccess::Full))
            .await;
        assert!(
            matches!(outcome, Outcome::UnknownIntegration),
            "{unknown}: {outcome:?}"
        );
    }
    assert_eq!(vendor.calls(), 0, "an unresolvable handle reached a vendor");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forgotten_token_is_made_again() {
    let vendor = Counting::new(Answer::Token { rotates: false }, Duration::ZERO);
    let broker = broker(&vendor);
    let (workspace, handle) = (workspace(), zoho_handle());
    let asked = || ask(&workspace, &handle, GithubAccess::Full);

    assert!(broker.mint(asked()).await.minted().is_some());
    assert_eq!(vendor.calls(), 1);
    broker.forget(&asked()).await;
    assert!(broker.mint(asked()).await.minted().is_some());
    assert_eq!(vendor.calls(), 2, "a forgotten token is made again");
}

#[test]
fn a_stored_handle_hands_back_what_it_holds_and_refuses_when_it_holds_nothing() {
    let held = stored(&json!({INTEGRATION: "static", "token": "ghp_stored"}));
    let minted = held.minted().expect("a static handle carries its token");
    assert_eq!(minted.token.as_str(), "ghp_stored");
    assert_eq!(minted.expires_at, NEVER_EXPIRES);
    assert!(minted.rotated_refresh_token.is_none());

    assert!(matches!(
        stored(&json!({INTEGRATION: "static"})),
        Outcome::ReconnectRequired
    ));
}

/// A client no exchange here dials: every one is refused, or served from the
/// stored handle, before transport.
#[expect(
    clippy::disallowed_methods,
    reason = "every exchange here is refused before dialling, so the client never sends a request"
)]
fn undialled_client() -> reqwest::Client {
    reqwest::Client::new()
}

#[tokio::test]
async fn an_unconfigured_platform_degrades_only_the_connectors_it_cannot_serve() {
    let registry = Registry;
    let empty = Vendors::new(unreachable_db(), Platform::empty(), undialled_client());
    let workspace = workspace();

    for name in ["github", "zoho"] {
        let connector = registry.resolve(name).expect("shipped connector resolves");
        let handle = json!({INTEGRATION: name});
        assert!(matches!(
            empty
                .exchange(connector, ask(&workspace, &handle, GithubAccess::Full))
                .await,
            Outcome::Unconfigured
        ));
    }

    // A static handle needs no platform app, so an empty platform still serves it.
    let static_connector = registry.resolve("static").expect("static resolves");
    let static_handle = json!({INTEGRATION: "static", "token": "held"});
    assert!(
        empty
            .exchange(
                static_connector,
                Ask {
                    workspace_id: &workspace,
                    handle: &static_handle,
                    github_access: GithubAccess::Full,
                    now: NOW,
                },
            )
            .await
            .minted()
            .is_some()
    );
}

#[tokio::test]
async fn a_configured_platform_dispatches_each_connector_to_its_own_vendor() {
    let registry = Registry;
    let workspace = workspace();
    let configured = Platform::empty()
        .with_github(GithubApp {
            app_id: 7,
            private_key_pem: "not a key".to_owned().into(),
        })
        .with_oauth(
            "zoho",
            OauthApp {
                client_id: "client".to_owned(),
                client_secret: "secret".to_owned().into(),
            },
        );
    let vendors = Vendors::new(unreachable_db(), configured, undialled_client());

    let github = registry.resolve("github").expect("GitHub resolves");
    let github_handle = json!({INTEGRATION: "github", "installation_id": 7});
    assert!(matches!(
        vendors
            .exchange(
                github,
                ask(&workspace, &github_handle, GithubAccess::ReadOnly)
            )
            .await,
        Outcome::MintFailed(Retry::Permanent)
    ));

    // A refresh connector reads its app's row, and a database that will not
    // answer is a failure the caller may retry.
    let capture = Capture::install();
    let zoho = registry.resolve("zoho").expect("Zoho resolves");
    assert!(matches!(
        vendors
            .exchange(zoho, ask(&workspace, &zoho_handle(), GithubAccess::Full))
            .await,
        Outcome::MintFailed(Retry::Transient)
    ));
    let line = capture.only(EVENT_ADDRESS_UNREAD);
    assert_eq!(line.field("app"), Some("zoho"));
    assert_eq!(
        line.field("error_code"),
        Some(error_code::INTERNAL_DB_UNAVAILABLE.as_str())
    );
}

#[test]
fn an_address_no_secret_may_be_posted_to_is_refused_naming_the_app() {
    for (published, reason) in [
        (None, "not_published"),
        (Some("http://auth.example.com/token"), "invalid_scheme"),
        (Some("https://10.0.0.1/token"), "blocked_host"),
        (Some("https://localhost/token"), "blocked_host"),
        (Some(""), "invalid_scheme"),
    ] {
        let capture = Capture::install();
        let refused = usable("jira", published.map(str::to_owned));
        assert!(matches!(refused, Err(Outcome::Unconfigured)), "{reason}");
        let line = capture.only(EVENT_ADDRESS_UNUSABLE);
        assert_eq!(line.field("app"), Some("jira"));
        assert_eq!(line.field("reason"), Some(reason), "{published:?}");
        assert_eq!(
            line.field("error_code"),
            Some(error_code::CRED_BROKER_NOT_CONFIGURED.as_str())
        );
    }

    let address = "https://auth.example.com/token";
    assert!(matches!(usable("jira", Some(address.to_owned())), Ok(kept) if kept == address));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cached_token_inside_the_expiry_skew_is_reminted() {
    let vendor = Counting::new(Answer::Token { rotates: false }, Duration::ZERO);
    let broker = broker(&vendor);
    let workspace = workspace();
    let handle = zoho_handle();

    broker
        .mint(ask(&workspace, &handle, GithubAccess::Full))
        .await;
    let mut expired = ask(&workspace, &handle, GithubAccess::Full);
    expired.now = IN_AN_HOUR;
    broker.mint(expired).await;

    assert_eq!(vendor.calls(), 2, "the stale cache entry was served");
}
