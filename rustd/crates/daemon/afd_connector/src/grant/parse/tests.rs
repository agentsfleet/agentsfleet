//! What a provider's exchange answer must and must not become a grant.
//!
//! Negative-heavy: a grant that parses out of a body it should have refused is
//! a connector the dashboard shows as connected and that never works, and the
//! person who pressed Connect has no way to tell.
//!
//! Every wire field and fixture value below is a `const`. RULE UFS counts a
//! test file like any other, and it is right to: these names are what three
//! cases each read, remove and assert on, so a literal repeated across them is
//! a rename waiting to pass while proving nothing.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "a test asserts by panicking, and a fixture reads its own JSON by \
              index; the manifest's restriction set is for the daemon"
)]

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::{InstallClaim, refresh_triple, slack};
use crate::provider::Provider;

/// The instant `millis` after the epoch: fixtures here are spelled in the
/// milliseconds the stored shape carries.
fn at(millis: i64) -> Timestamp {
    Timestamp::from_millisecond(millis).expect("the fixture instant is in range")
}

/// The instant every refresh case connects at.
const NOW: i64 = 1_700_000_000_000;

/// Wire fields these fixtures are built from and asserted on.
const ACCESS_TOKEN: &str = "access_token";
/// See [`ACCESS_TOKEN`].
const REFRESH_TOKEN: &str = "refresh_token";
/// See [`ACCESS_TOKEN`].
const EXPIRES_IN: &str = "expires_in";
/// See [`ACCESS_TOKEN`].
const ACCOUNT_ID: &str = "id";
/// See [`ACCESS_TOKEN`].
const TEAM: &str = "team";
/// See [`ACCESS_TOKEN`].
const AUTHED_USER: &str = "authed_user";
/// See [`ACCESS_TOKEN`].
const BOT_USER_ID: &str = "bot_user_id";
/// See [`ACCESS_TOKEN`].
const OK: &str = "ok";

/// Fixture values, so a case asserts on the same bytes the fixture carried.
const BOT_TOKEN_VALUE: &str = "xoxb-fixture";
/// See [`BOT_TOKEN_VALUE`].
const BOT_USER_VALUE: &str = "U9";
/// See [`BOT_TOKEN_VALUE`].
const TEAM_ID_VALUE: &str = "T024BE7LH";
/// See [`BOT_TOKEN_VALUE`].
const TEAM_NAME_VALUE: &str = "Acme Inc";
/// See [`BOT_TOKEN_VALUE`].
const INSTALLER_VALUE: &str = "U42";
/// See [`BOT_TOKEN_VALUE`].
const ACCESS_TOKEN_VALUE: &str = "at-fixture";
/// See [`BOT_TOKEN_VALUE`].
const REFRESH_TOKEN_VALUE: &str = "rt-fixture";

/// How long the refresh fixture's access token lives.
// pin test: literal is the contract
const EXPIRES_IN_SECONDS: i64 = 3600;

/// A Slack install answer carrying everything the handle needs.
fn slack_answer() -> Value {
    let mut answer = json!({});
    answer[OK] = json!(true);
    answer[ACCESS_TOKEN] = json!(BOT_TOKEN_VALUE);
    answer[BOT_USER_ID] = json!(BOT_USER_VALUE);
    answer["scope"] = json!("app_mentions:read,chat:write");
    answer[TEAM] = json!({});
    answer[TEAM][ACCOUNT_ID] = json!(TEAM_ID_VALUE);
    answer[TEAM]["name"] = json!(TEAM_NAME_VALUE);
    answer[AUTHED_USER] = json!({});
    answer[AUTHED_USER][ACCOUNT_ID] = json!(INSTALLER_VALUE);
    answer
}

#[test]
fn slack_person_authority_comes_only_from_a_bounded_oauth_user_identity() {
    let mut body = slack_answer();
    body[AUTHED_USER][ACCOUNT_ID] = json!("UVERIFIED");
    assert_eq!(
        slack(&body)
            .expect("valid grant")
            .external_person_id
            .as_deref(),
        Some("UVERIFIED")
    );
    for invalid in [
        "U".to_owned(),
        "quoted UVERIFIED".to_owned(),
        "uverified".to_owned(),
        format!("U{}", "A".repeat(64)),
    ] {
        body[AUTHED_USER][ACCOUNT_ID] = json!(invalid);
        assert!(
            slack(&body)
                .expect("bot grant remains valid")
                .external_person_id
                .is_none()
        );
    }
    body.as_object_mut()
        .expect("fixture object")
        .remove(AUTHED_USER);
    assert!(
        slack(&body)
            .expect("bot-only grant")
            .external_person_id
            .is_none()
    );
}

/// A refresh-grant answer carrying the triple.
fn refresh_answer() -> Value {
    let mut answer = json!({});
    answer[ACCESS_TOKEN] = json!(ACCESS_TOKEN_VALUE);
    answer[REFRESH_TOKEN] = json!(REFRESH_TOKEN_VALUE);
    answer[EXPIRES_IN] = json!(EXPIRES_IN_SECONDS);
    answer
}

/// The fixture with one field taken out of it.
fn without(mut answer: Value, absent: &str) -> Value {
    answer
        .as_object_mut()
        .expect("the fixture is an object")
        .remove(absent);
    answer
}

/// Slack's answer seals only `bot_token` in vault and places public metadata
/// on the `connector.installs` row.
#[test]
fn a_slack_install_answer_becomes_a_handle_and_a_routing_row() {
    let grant = slack(&slack_answer()).expect("a complete install answer");

    assert_eq!(grant.handle.len(), 1);
    assert_eq!(grant.handle["bot_token"], json!(BOT_TOKEN_VALUE));
    for public_key in ["integration", BOT_USER_ID, "team_id", "team_name", "scopes"] {
        assert!(
            !grant.handle.contains_key(public_key),
            "public field `{public_key}` must stay out of vault.secrets"
        );
    }

    let install = grant.install.expect("Slack routes inbound events back");
    assert_eq!(install.external_account_id, TEAM_ID_VALUE);
    assert_eq!(install.claim, InstallClaim::Repoint);
    assert_eq!(install.metadata[BOT_USER_ID], json!(BOT_USER_VALUE));
    assert_eq!(install.metadata["team_name"], json!(TEAM_NAME_VALUE));
    assert_eq!(
        install.metadata["scopes"],
        json!("app_mentions:read,chat:write")
    );
}

/// A refused install is refused even though the transport said 200.
///
/// Slack answers `ok:false` with an HTTP success, so a caller checking only the
/// status would seal a handle carrying no token — see the module note in
/// [`super`].
#[test]
fn a_slack_answer_saying_not_ok_is_no_grant() {
    let mut refused = slack_answer();
    refused[OK] = json!(false);

    assert!(slack(&refused).is_none());
}

/// Every field the Slack handle cannot be built without refuses when absent.
///
/// The team NAME is deliberately not in this list: it is a label, and a team
/// that has not set one is a real install rather than a broken answer.
#[test]
fn a_slack_answer_missing_a_required_field_is_no_grant() {
    for absent in [ACCESS_TOKEN, BOT_USER_ID, TEAM] {
        let answer = without(slack_answer(), absent);

        assert!(slack(&answer).is_none(), "`{absent}` is required");
    }
}

/// A team with no name still installs.
#[test]
fn a_slack_team_without_a_name_still_yields_a_grant() {
    let mut answer = slack_answer();
    answer[TEAM] = json!({});
    answer[TEAM][ACCOUNT_ID] = json!(TEAM_ID_VALUE);

    let grant = slack(&answer).expect("a nameless team is a real install");

    let install = grant.install.expect("routing row");
    assert!(!install.metadata.contains_key("team_name"));
    assert_eq!(install.external_account_id, TEAM_ID_VALUE);
}

/// The durable handle carries refresh material and optional fallback metadata.
#[test]
fn a_refresh_triple_keeps_only_the_material_the_broker_uses() {
    let grant = refresh_triple(
        Provider::Linear,
        &refresh_answer(),
        Some(Provider::Linear.display_name()),
        at(NOW),
        Map::new(),
    )
    .expect("a complete triple");

    assert_eq!(grant.handle["integration"], json!(Provider::Linear.id()));
    assert!(!grant.handle.contains_key(ACCESS_TOKEN));
    assert_eq!(grant.handle[REFRESH_TOKEN], json!(REFRESH_TOKEN_VALUE));
    assert_eq!(grant.handle["connected_at_ms"], json!(NOW));
    assert_eq!(
        grant.handle["label"],
        json!(Provider::Linear.display_name()),
    );
    assert!(
        grant.install.is_none(),
        "a refresh connector wakes no fleet, so it routes nothing back",
    );

    let without_label = refresh_triple(
        Provider::Linear,
        &refresh_answer(),
        None,
        at(NOW),
        Map::new(),
    )
    .expect("a complete triple without label");
    assert!(!without_label.handle.contains_key("label"));
}

/// A provider's own fields ride the shared parse rather than a copy of it.
#[test]
fn a_providers_extra_fields_are_carried_into_the_handle() {
    let base = "https://accounts.zoho.eu";
    let mut extras = Map::new();
    extras.insert("accounts_base".into(), json!(base));

    let grant = refresh_triple(
        Provider::Zoho,
        &refresh_answer(),
        Some(base),
        at(NOW),
        extras,
    )
    .expect("a complete triple");

    assert_eq!(grant.handle["accounts_base"], json!(base));
    assert_eq!(grant.handle["integration"], json!(Provider::Zoho.id()));
}

/// Each leg of the triple is required, and an access token alone is not one.
///
/// A grant with no refresh token looks connected and stops working when the
/// access token expires, which is the failure the person hears about an hour
/// later with nothing in the log to connect it to the connect.
#[test]
fn a_triple_missing_any_of_its_three_legs_is_no_grant() {
    for absent in [ACCESS_TOKEN, REFRESH_TOKEN, EXPIRES_IN] {
        let answer = without(refresh_answer(), absent);

        let refused = refresh_triple(
            Provider::Jira,
            &answer,
            Some(Provider::Jira.display_name()),
            at(NOW),
            Map::new(),
        );

        assert!(refused.is_none(), "`{absent}` is required");
    }
}

/// An `expires_in` that is not a number is not an expiry.
#[test]
fn a_non_numeric_expiry_is_no_grant() {
    let mut answer = refresh_answer();
    answer[EXPIRES_IN] = json!(EXPIRES_IN_SECONDS.to_string());

    let refused = refresh_triple(
        Provider::Jira,
        &answer,
        Some(Provider::Jira.display_name()),
        at(NOW),
        Map::new(),
    );

    assert!(refused.is_none());
}

/// Large access tokens cannot overflow the durable credential's size limit.
#[test]
fn an_initial_access_token_larger_than_the_vault_limit_is_not_stored() {
    let mut answer = refresh_answer();
    answer[ACCESS_TOKEN] = json!("a".repeat(afd_vault::MAX_DATA_BYTES + 1));
    let grant = refresh_triple(
        Provider::Jira,
        &answer,
        Some("Support Jira"),
        at(NOW),
        Map::new(),
    )
    .expect("a complete exchange");
    let raw = serde_json::value::to_raw_value(&grant.handle).expect("handle object");
    afd_vault::SecretBody::parse(&raw, afd_vault::Kind::Connection)
        .expect("the refresh grant fits the vault");
    assert!(!grant.handle.contains_key(ACCESS_TOKEN));
    assert_eq!(grant.handle[REFRESH_TOKEN], json!(REFRESH_TOKEN_VALUE));
}
