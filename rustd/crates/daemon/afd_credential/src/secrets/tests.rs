//! Unit tests for credential routing by explicit vault kind.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]
use std::collections::BTreeSet;

use super::{Declared, Registry, Rotated, declared, rotate_refresh_token};
use af_core::error_code;
use af_core::id::Uuid7;
use afd_vault::Kind;
use serde_json::json;

fn unreachable_vault() -> afd_vault::Vault {
    afd_vault::Vault::new(
        afd_db::test_util::unreachable_db(),
        std::sync::Arc::new(af_crypto::secret::Kek::from_bytes([0x2a; 32])),
        af_crypto::entropy::Entropy::new(),
    )
}

fn workspace() -> Uuid7 {
    Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011").expect("a fixture identifier")
}

#[tokio::test]
async fn a_fleet_declaring_no_credential_reads_nothing_from_the_vault() {
    let none = declared(&unreachable_vault(), &workspace(), &[], &Registry)
        .await
        .expect("an empty declaration needs no datastore");

    assert!(none.secrets_map().is_empty());
    assert_eq!(none.mintable(), []);
}

#[tokio::test]
async fn a_declared_name_the_vault_refuses_is_a_missing_credential() {
    let _capture = af_core::test_util::trace::Capture::install();
    let refused = declared(&unreachable_vault(), &workspace(), &[""], &Registry)
        .await
        .expect_err("a refused name holds no credential");

    assert_eq!(refused.code(), error_code::AGENTSFLEET_CREDENTIAL_MISSING);
}

#[tokio::test]
async fn a_rotation_into_a_name_the_vault_refuses_is_skipped_without_a_read() {
    for name in ["", &"n".repeat(65)] {
        let rotated =
            rotate_refresh_token(&unreachable_vault(), &workspace(), name, "posted", "next")
                .await
                .expect("a refused name is skipped, not failed");

        assert_eq!(rotated, Rotated::SkippedStale, "{name:?}");
    }
}

fn routed(entries: &[(&str, Kind, serde_json::Value, bool)]) -> Declared {
    let mut declared = Declared::default();
    for (name, kind, stored, allow_mcp) in entries {
        declared
            .route(
                (*name).to_owned(),
                *kind,
                stored.clone(),
                *allow_mcp,
                &Registry,
            )
            .expect("a well-formed credential routes");
    }
    declared
}

#[test]
fn a_custom_secret_sign_in_ships_its_stored_value() {
    let declared = routed(&[(
        "fly",
        Kind::CustomSecret,
        json!({"host": "api.fly.io", "token": "FlyTokenXyz"}),
        false,
    )]);

    assert_eq!(
        declared.secrets_map().get("fly"),
        Some(&json!({"host": "api.fly.io", "token": "FlyTokenXyz"}))
    );
    assert_eq!(declared.mintable(), []);
}

#[test]
fn a_mintable_connection_handle_never_reaches_the_map() {
    let declared = routed(&[(
        "github",
        Kind::Connection,
        json!({"integration": "github", "installation_id": "42", "app_id": "7"}),
        false,
    )]);

    assert!(declared.secrets_map().is_empty());
    assert_eq!(
        declared.mintable(),
        [super::Mintable {
            name: "github".into(),
            integration: "github".into(),
            allowed_hosts: ["api.github.com".into(), "uploads.github.com".into()].into(),
        }]
    );
}

#[test]
fn non_deliverable_kinds_are_omitted_even_when_named() {
    let declared = routed(&[
        (
            "analytics-posthog",
            Kind::PlatformKey,
            json!({"api_key": "phc_secret"}),
            false,
        ),
        (
            "model-anthropic",
            Kind::ProviderKey,
            json!({"provider": "anthropic", "api_key": "sk-ant"}),
            false,
        ),
        (
            "gw",
            Kind::CustomEndpoint,
            json!({"provider": "openai-compatible", "api_key": "sk-gw"}),
            false,
        ),
        (
            "hook",
            Kind::WebhookSecret,
            json!({"webhook_secret": "whsec"}),
            false,
        ),
        (
            afd_vault::CHECKPOINT_KEY_NAME,
            Kind::EncryptionKey,
            json!({"key": "001122"}),
            false,
        ),
        (
            "slack",
            Kind::Connection,
            json!({"integration": "slack", "bot_token": "xoxb"}),
            false,
        ),
        (
            "pushover",
            Kind::Connection,
            json!({"integration": "pushover", "user_key": "u123"}),
            false,
        ),
        (
            "notion-mcp",
            Kind::Connection,
            json!({"access_token": "at", "refresh_token": "rt"}),
            false,
        ),
        (
            "stripe",
            Kind::CustomSecret,
            json!({"host": "api.stripe.com", "token": "tok"}),
            false,
        ),
    ]);

    assert_eq!(
        declared.secrets_map().keys().collect::<Vec<_>>(),
        ["stripe"]
    );
    assert_eq!(declared.mintable(), []);
}

#[test]
fn hosted_mcp_connection_delivers_only_token_and_never_refresh_token() {
    let declared = routed(&[(
        "notion-mcp",
        Kind::Connection,
        json!({
            "access_token": "fixture-access",
            "refresh_token": "fixture-refresh",
            "connected_at_ms": 123
        }),
        true,
    )]);

    assert_eq!(
        declared.secrets_map().get("notion-mcp"),
        Some(&json!({"token": "fixture-access"}))
    );
    assert_eq!(declared.mintable(), []);
}

#[test]
fn connection_wins_over_custom_secret_when_both_claim_a_host() {
    let _capture = af_core::test_util::trace::Capture::install();
    let mut declared = routed(&[
        (
            "github",
            Kind::Connection,
            json!({"integration": "github", "installation_id": "42"}),
            false,
        ),
        (
            "gh-pat",
            Kind::CustomSecret,
            json!({"host": "api.github.com", "token": "pat-123"}),
            false,
        ),
        (
            "gh-mcp",
            Kind::CustomSecret,
            json!({"host": "api.github.com", "token": "mcp-123"}),
            false,
        ),
        (
            "hostless",
            Kind::CustomSecret,
            json!({"token": "no-host-123"}),
            false,
        ),
        (
            "stripe",
            Kind::CustomSecret,
            json!({"host": "api.stripe.com", "token": "sk-123"}),
            false,
        ),
    ]);

    declared.omit_hosts_claimed_by_connections(&BTreeSet::from(["gh-mcp"]));

    assert!(declared.secrets_map().get("gh-pat").is_none());
    assert!(declared.secrets_map().get("gh-mcp").is_some());
    assert!(declared.secrets_map().get("hostless").is_some());
    assert!(declared.secrets_map().get("stripe").is_some());
    assert_eq!(declared.mintable().len(), 1);
}

#[test]
fn a_custom_secret_that_is_not_a_valid_sign_in_is_refused() {
    for body in [
        json!("just-a-token"),
        json!(["a", "b"]),
        json!(42),
        json!({"api_key": "bare-key"}),
    ] {
        let mut declared = Declared::default();
        declared
            .route(
                "cred".to_owned(),
                Kind::CustomSecret,
                body,
                false,
                &Registry,
            )
            .expect_err("a custom_secret that is not a valid sign-in is refused");
    }
}

#[test]
fn a_declaration_never_renders_its_stored_values() {
    let declared = routed(&[
        (
            "fly",
            Kind::CustomSecret,
            json!({"host": "api.fly.io", "token": "FlyTokenXyz"}),
            false,
        ),
        (
            "github",
            Kind::Connection,
            json!({"integration": "github"}),
            false,
        ),
    ]);
    let rendered = format!("{declared:?}");

    assert!(!rendered.contains("FlyTokenXyz"), "{rendered}");
    assert!(rendered.contains("fly"));
    assert!(rendered.contains("github"));
}

#[test]
fn route_scrub_entry_skips_invalid_json_and_non_object_custom_secrets() {
    let _capture = af_core::test_util::trace::Capture::install();
    let mut declared = Declared::default();
    let bad_json = afd_vault::OpenedSecret {
        kind: Kind::CustomSecret,
        bytes: af_crypto::secret::SecretBytes::new(b"{bad".to_vec()),
    };
    super::route_scrub_entry(&mut declared, "corrupt", &bad_json, false, &Registry);
    let non_obj = afd_vault::OpenedSecret {
        kind: Kind::CustomSecret,
        bytes: af_crypto::secret::SecretBytes::new(br#""scalar""#.to_vec()),
    };
    super::route_scrub_entry(&mut declared, "scalar", &non_obj, false, &Registry);
    assert!(declared.secrets_map().is_empty());
}
