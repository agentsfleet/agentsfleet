#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_crypto::secret::SecretBytes;
use afd_vault::bag::{BagFault, parse};

use super::{ConnectorApp, SigningSecret, SubscriptionApp};
use crate::Provider;
use crate::registry::test_apps::{app_entry, read, with};

fn stored(json: &str) -> SecretBytes {
    SecretBytes::new(json.as_bytes().to_vec())
}

/// Every shape that names no usable value reads as absent.
///
/// Each of these reaching the caller as "not configured" is what makes the
/// refusal `UZ-CONN-001` rather than an exchange attempted with an empty
/// client secret.
#[test]
fn no_unusable_shape_yields_a_field() {
    let unusable = [
        ("{}", BagFault::Missing("client_id")),
        (r#"{"other":"x"}"#, BagFault::Missing("client_id")),
        (r#"{"client_id":42}"#, BagFault::Malformed),
        (r#"{"client_id":null}"#, BagFault::Missing("client_id")),
        (r#"{"client_id":""}"#, BagFault::Missing("client_id")),
        (r#"{"client_id":{"nested":"x"}}"#, BagFault::Malformed),
        (r#"{"client_id":"cid"}"#, BagFault::Missing("client_secret")),
        (r#"["cid","csec"]"#, BagFault::Malformed),
    ];
    for (body, fault) in unusable {
        assert_eq!(
            parse::<ConnectorApp>(&stored(body))
                .and_then(|app| app.usable_for(Provider::Slack))
                .err(),
            Some(fault),
            "`{body}` names no usable app"
        );
    }
}

/// Its vendor issues a public client no secret, so there is none to hold.
#[test]
fn a_public_client_needs_only_its_id() {
    let public = serde_json::json!({"client_auth": "none"});
    let app = read(with(app_entry("cobalt-finch-mcp"), &public)).expect("a usable entry");

    let held = parse::<ConnectorApp>(&stored(r#"{"client_id":"cid"}"#))
        .and_then(|bag| bag.usable_for(app.provider()))
        .expect("the id alone is enough");
    assert_eq!(held.client_id, "cid");
    assert!(held.client_secret.is_none());
}

/// The three fields are read out of one document, each on its own.
#[test]
fn the_three_fields_of_one_bag_are_read_apart() {
    let body = stored(r#"{"client_id":"cid","client_secret":"csec","signing_secret":"ssec"}"#);

    let app = parse::<ConnectorApp>(&body)
        .expect("a complete app parses")
        .0;
    assert_eq!(app.client_id, "cid");
    let secret = app.client_secret.expect("the bag holds a secret");
    assert_eq!(secret.expose(), b"csec");
    let signing = parse::<SigningSecret>(&body).expect("the signing secret parses");
    assert_eq!(signing.0.expose(), b"ssec");
}

/// A malformed field of one half does not fail the other half's read.
#[test]
fn a_malformed_oauth_field_does_not_break_the_signing_read() {
    let body = stored(r#"{"client_id":42,"signing_secret":"ssec"}"#);

    assert_eq!(
        parse::<ConnectorApp>(&body).err(),
        Some(BagFault::Malformed)
    );
    let signing = parse::<SigningSecret>(&body).expect("the signing half is well formed");
    assert_eq!(signing.0.expose(), b"ssec");
}

/// A bag with the OAuth pair and no signing secret is still an OAuth app.
#[test]
fn a_bag_without_a_signing_secret_still_carries_its_oauth_pair() {
    let body = stored(r#"{"client_id":"cid","client_secret":"csec"}"#);

    assert_eq!(parse::<ConnectorApp>(&body).err(), None);
    assert_eq!(
        parse::<SigningSecret>(&body).err(),
        Some(BagFault::Missing("signing_secret"))
    );
}

#[test]
fn subscription_bag_requires_both_token_and_valid_subscription_code() {
    let valid = stored(r#"{"token":"tok-abc","subscription_code":"sub-123"}"#);
    let parsed = parse::<SubscriptionApp>(&valid).expect("valid subscription bag");
    assert_eq!(parsed.0.token.expose(), "tok-abc");
    assert_eq!(parsed.0.subscription_code, "sub-123");

    for (body, fault) in [
        ("{}", BagFault::Missing("token")),
        (r#"{"token":"tok"}"#, BagFault::Missing("subscription_code")),
        (
            r#"{"token":"tok","subscription_code":""}"#,
            BagFault::Missing("subscription_code"),
        ),
        (
            r#"{"token":"","subscription_code":"sub"}"#,
            BagFault::Missing("token"),
        ),
        (
            r#"{"token":"tok","subscription_code":"bad/code"}"#,
            BagFault::Unparsed("subscription_code"),
        ),
    ] {
        assert_eq!(
            parse::<SubscriptionApp>(&stored(body)).err(),
            Some(fault),
            "`{body}` must fail subscription bag validation"
        );
    }
}
