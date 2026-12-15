//! Unit tests for credential routing: the split between stored and mintable
//! credentials, and the refusals that end an event before any vault read.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]
use super::{Declared, Registry, Rotated, declared, rotate_refresh_token};
use af_core::error_code;
use af_core::id::Uuid7;
use serde_json::json;

/// A vault over a pool that never connects: a case that reaches it fails.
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

/// Most fleets declare no credential, and a delivery for one must not take
/// a pooled connection to learn that.
#[tokio::test]
async fn a_fleet_declaring_no_credential_reads_nothing_from_the_vault() {
    let none = declared(&unreachable_vault(), &workspace(), &[], &Registry)
        .await
        .expect("an empty declaration needs no datastore");

    assert!(none.secrets_map().is_empty());
    let mintable = none.mintable();
    assert!(mintable.is_empty(), "{mintable:?}");
}

/// A name the vault refuses cannot be held, so it is a missing credential
/// that ends the event, found without a read.
#[tokio::test]
async fn a_declared_name_the_vault_refuses_is_a_missing_credential() {
    let refused = declared(&unreachable_vault(), &workspace(), &[""], &Registry)
        .await
        .expect_err("a refused name holds no credential");

    assert_eq!(refused.code(), error_code::AGENTSFLEET_CREDENTIAL_MISSING);
}

// Value: protects=the workspace's checkpoint key never reaches a fleet's
// run as a declared credential; fails_when=resolution loads the reserved
// name like any other; why_new=a tenant could not write the name but a
// fleet could declare it and receive its bytes; seam=the resolution a run
// takes its credentials from, before any vault read.
#[tokio::test]
async fn a_fleet_cannot_declare_the_workspace_checkpoint_key() {
    let refused = declared(
        &unreachable_vault(),
        &workspace(),
        &[afd_vault::CHECKPOINT_KEY_NAME],
        &Registry,
    )
    .await
    .expect_err("the checkpoint key is no fleet's credential");

    assert_eq!(refused.code(), error_code::AGENTSFLEET_CREDENTIAL_MISSING);
}

/// A refused name holds no row to write a rotated token into, and says so
/// before it asks the datastore anything.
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

/// Routes `stored` under `name`, which is the whole of what the batch read
/// hands the split — so the split is provable with no vault.
fn routed(entries: &[(&str, serde_json::Value)]) -> Declared {
    let mut declared = Declared::default();
    for (name, stored) in entries {
        declared
            .route((*name).to_owned(), stored.clone(), &Registry)
            .expect("a well-formed credential routes");
    }
    declared
}

#[test]
fn a_static_credential_ships_its_stored_value() {
    let declared = routed(&[("fly", json!({"api_token": "FlyTokenXyz"}))]);

    assert_eq!(
        declared.secrets_map().get("fly"),
        Some(&json!({"api_token": "FlyTokenXyz"}))
    );
    let mintable = declared.mintable();
    assert!(mintable.is_empty(), "{mintable:?}");
}

#[test]
fn a_mintable_credentials_handle_never_reaches_the_map() {
    // Invariant 1, and the reason the split is a type: the stored App
    // config is dropped by the arm that classifies it, so there is no
    // later step that has to remember not to carry it.
    let declared = routed(&[(
        "gh",
        json!({"integration": "github", "installation_id": "42", "app_id": "7"}),
    )]);

    assert!(
        declared.secrets_map().is_empty(),
        "a mintable handle reached the map: {:?}",
        declared.secrets_map()
    );
    assert_eq!(
        declared.mintable(),
        [super::Mintable {
            name: "gh".into(),
            integration: "github".into(),
            allowed_hosts: ["api.github.com".into(), "uploads.github.com".into()].into(),
        }]
    );
}

#[test]
fn the_two_channels_stay_disjoint_across_a_mixed_set() {
    let declared = routed(&[
        ("fly", json!({"api_token": "t"})),
        ("gh", json!({"integration": "github"})),
        ("pat", json!({"integration": "static", "token": "ghp"})),
        (
            "zoho",
            json!({"integration": "zoho", "refresh_token": "rt"}),
        ),
    ]);

    let stored: Vec<_> = declared.secrets_map().keys().collect();
    assert_eq!(stored, ["fly", "pat"], "declaration order is preserved");
    let minted: Vec<_> = declared
        .mintable()
        .iter()
        .map(|entry| &*entry.name)
        .collect();
    assert_eq!(minted, ["gh", "zoho"]);
    assert!(
        minted
            .iter()
            .all(|name| !declared.secrets_map().contains_key(*name)),
        "a credential reached both channels"
    );
}

#[test]
fn a_static_credential_that_is_not_an_object_is_refused() {
    // The tool bridge addresses these by field. A bare string has no
    // fields, so `${secrets.name.field}` would resolve against nothing —
    // and it would do so at tool-call time, mid-run, after the work was
    // billed.
    for body in [json!("just-a-token"), json!(["a", "b"]), json!(42)] {
        let mut declared = Declared::default();
        declared
            .route("cred".to_owned(), body, &Registry)
            .expect_err("a non-object stored credential cannot be addressed");
    }
}

#[test]
fn a_declaration_never_renders_its_stored_values() {
    let declared = routed(&[
        ("fly", json!({"api_token": "FlyTokenXyz"})),
        ("gh", json!({"integration": "github"})),
    ]);
    let rendered = format!("{declared:?}");

    assert!(!rendered.contains("FlyTokenXyz"), "{rendered}");
    // The names and the mintable half DO render — an operator debugging a
    // mint needs both, and neither is a secret.
    assert!(rendered.contains("fly"));
    assert!(rendered.contains("github"));
}

#[test]
fn hosted_oauth_runners_receive_only_the_access_token() {
    let mut declared = Declared::with_parts(
        [(
            "notion-mcp",
            json!({
                "access_token": "fixture-access", "refresh_token": "fixture-refresh", "resource":"https://mcp.notion.com/mcp"
            }),
        )],
        [],
    );
    declared.keep_access_token("notion-mcp");
    assert_eq!(
        declared.secrets_map().get("notion-mcp"),
        Some(&json!({"access_token": "fixture-access"}))
    );
}
