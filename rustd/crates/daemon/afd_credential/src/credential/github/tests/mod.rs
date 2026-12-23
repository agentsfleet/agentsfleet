//! Verification of minted GitHub App installation tokens against installation
//! capabilities and run mode (`Full` vs `ReadOnly`).
#![expect(
    clippy::expect_used,
    clippy::needless_pass_by_value,
    reason = "tests assert by panicking and fixtures pass owned values"
)]

use jiff::Timestamp;
use serde_json::json;

use super::{
    Exchange, GithubAccess, Granted, Installed, Overreach, Permission, TokenRequest, installation,
    installation_id, mint,
};
use crate::credential::outcome::{Outcome, Retry};
use crate::credential::platform::GithubApp;

const PERMISSIONS: &str = "permissions";

fn granted(permissions: serde_json::Value) -> Granted {
    serde_json::from_value(json!({
        "token": "ghs_fixture",
        "expires_at": "2026-06-26T16:30:00Z",
        PERMISSIONS: permissions,
    }))
    .expect("well-formed fixture response")
}

fn installed(permissions: serde_json::Value) -> Installed {
    serde_json::from_value(json!({PERMISSIONS: permissions}))
        .expect("well-formed fixture installation")
}

fn full_installation() -> Installed {
    installed(json!({
        "actions": "read",
        "checks": "read",
        "contents": "write",
        "issues": "write",
        "pull_requests": "write",
        "workflows": "write",
        "metadata": "read",
    }))
}

#[test]
fn full_mode_accepts_any_subset_of_installed_permissions_without_repositories_array() {
    let inst = full_installation();
    let token = granted(json!({
        "contents": "write",
        "issues": "write",
        "pull_requests": "write",
        "workflows": "write",
        "actions": "read",
        "checks": "read",
        "metadata": "read",
    }));
    let debug = format!("{token:?}");
    assert!(debug.contains("Granted") && debug.contains("[REDACTED]"));
    assert!(!debug.contains(token.token.as_str()));

    assert_eq!(token.verify(GithubAccess::Full, &inst), Ok(()));
}

#[test]
fn read_only_mode_refuses_any_writable_permission() {
    let inst = full_installation();
    for (case, permissions) in [
        (
            "contents write",
            json!({"contents": "write", "metadata": "read"}),
        ),
        (
            "pull_requests write",
            json!({"contents": "read", "pull_requests": "write"}),
        ),
        (
            "workflows write",
            json!({"contents": "read", "workflows": "write"}),
        ),
        ("admin level", json!({"contents": "admin"})),
    ] {
        assert_eq!(
            granted(permissions).verify(GithubAccess::ReadOnly, &inst),
            Err(Overreach::Permissions),
            "{case}"
        );
    }

    assert_eq!(
        granted(
            json!({"contents": "read", "actions": "read", "checks": "read", "metadata": "read"})
        )
        .verify(GithubAccess::ReadOnly, &inst),
        Ok(())
    );
}

#[test]
fn verify_refuses_permissions_beyond_the_installation() {
    let inst = installed(json!({"contents": "read", "metadata": "read"}));
    assert_eq!(
        granted(json!({"contents": "write"})).verify(GithubAccess::Full, &inst),
        Err(Overreach::Permissions)
    );
    assert_eq!(
        granted(json!({"contents": "read", "administration": "write"}))
            .verify(GithubAccess::Full, &inst),
        Err(Overreach::Permissions)
    );
    assert_eq!(
        granted(json!({"contents": "read", "packages": "maintain"}))
            .verify(GithubAccess::Full, &inst),
        Err(Overreach::Permissions)
    );
}

#[test]
fn verify_refuses_empty_permissions() {
    let inst = full_installation();
    assert_eq!(
        granted(json!({})).verify(GithubAccess::Full, &inst),
        Err(Overreach::Unstated)
    );
    assert_eq!(
        granted(json!({})).verify(GithubAccess::ReadOnly, &inst),
        Err(Overreach::Unstated)
    );
}

#[test]
fn permission_levels_order_so_that_stronger_is_greater() {
    assert!(Permission::Read < Permission::Write);
    assert!(Permission::Write < Permission::Admin);
    assert!(Permission::Admin < Permission::Unknown);
}

#[test]
fn installation_ids_accept_only_unsigned_numbers_and_decimal_strings() {
    assert_eq!(installation_id(&json!(42)), Some(42));
    assert_eq!(installation_id(&json!("42")), Some(42));
    for invalid in [json!(-1), json!("not-a-number"), json!({}), json!([])] {
        assert_eq!(installation_id(&invalid), None);
    }
}

#[test]
fn a_handle_names_its_installation_only_through_the_installation_field() {
    assert_eq!(
        installation(&json!({"integration": "github", "installation_id": "42"})),
        Some(42)
    );
    assert_eq!(installation(&json!({"installation_id": 42})), Some(42));
    for unreadable in [
        json!({"integration": "github"}),
        json!({"installation_id": "not-a-number"}),
        json!({"installation_id": {"id": 42}}),
        json!({"installation": 42}),
        json!([42]),
        json!("42"),
    ] {
        assert_eq!(installation(&unreadable), None, "{unreadable}");
    }
}

#[tokio::test]
async fn mint_refuses_before_transport_when_inputs_are_unusable() {
    let app = GithubApp {
        app_id: 7,
        private_key_pem: "not a private key".to_owned().into(),
    };
    let usable_handle = json!({"installation_id": 42});
    let http = unused_client();

    let absent_installation = mint(Exchange {
        app: &app,
        handle: &json!({}),
        access: GithubAccess::Full,
        http: &http,
        now: Timestamp::UNIX_EPOCH,
        token_ttl: crate::credential::github::INSTALLATION_TOKEN_TTL,
    })
    .await;
    assert!(matches!(absent_installation, Outcome::ReconnectRequired));

    let bad_key = mint(Exchange {
        app: &app,
        handle: &usable_handle,
        access: GithubAccess::Full,
        http: &http,
        now: Timestamp::UNIX_EPOCH,
        token_ttl: crate::credential::github::INSTALLATION_TOKEN_TTL,
    })
    .await;
    assert!(matches!(bad_key, Outcome::MintFailed(Retry::Permanent)));
}

#[expect(
    clippy::disallowed_methods,
    reason = "the client never dials; every mint it backs refuses before transport"
)]
fn unused_client() -> reqwest::Client {
    reqwest::Client::new()
}

mod fake_github;
mod request;
mod signed;
mod transport;
mod unrequested;
