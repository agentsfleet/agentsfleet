//! The verbs, driven over the deployment the parent stood up.

use afd_connector::registry::test_apps::{native_entry, publish_app, with};

use super::*;

#[tokio::test]
async fn a_jira_connect_lands_a_grant_naming_the_site_it_was_scoped_to() {
    let vendor = FakeAtlassian::serving_with_token("a".repeat(afd_vault::MAX_DATA_BYTES + 1)).await;
    let round = Round::create(&vendor).await;
    connect_provider(&round, Provider::Jira, None).await;

    // The handoff, asserted where it lands rather than where it is passed.
    let grant = round.landed_grant().await;
    assert_eq!(field_of(&grant, "integration"), Some("jira"));
    assert_eq!(field_of(&grant, "access_token"), None);
    assert_eq!(
        field_of(&grant, "refresh_token"),
        Some(vendor::REFRESH_TOKEN)
    );
    // Public site metadata lives in `connector.installs` (`external_account_id`
    // + `metadata`), never `vault.secrets`.
    assert_eq!(field_of(&grant, "cloud_id"), None);
    assert_eq!(field_of(&grant, "site_url"), None);
    assert_eq!(field_of(&grant, "label"), None);
    let handle = round
        .grants()
        .grant_handle(&round.tenant, Provider::Jira)
        .await
        .expect("grant handle reads")
        .expect("Jira handle exists");
    assert_eq!(handle.field("cloud_id"), Some(vendor::CLOUD_ID));
    assert_eq!(handle.field("site_url"), Some(vendor::SITE_URL));
    assert_eq!(handle.field("label"), Some(vendor::SITE_NAME));
    let conn = round
        .grants()
        .connection(&round.tenant, Provider::Jira)
        .await
        .expect("connection reads")
        .expect("Jira is connected");
    assert_eq!(conn.label.as_deref(), Some(vendor::SITE_NAME));
    assert_eq!(
        vendor.redeemed_code().await.as_deref(),
        Some(CODE),
        "the vendor was handed a code this connect did not mint"
    );
    round.cleanup().await;
}

#[tokio::test]
async fn a_spent_nonce_cannot_be_spent_again() {
    // The single-use half of the round trip. A state is a bearer value the
    // browser carried, so a replayed callback must not land a second grant —
    // and the nonce is the only thing that says the first one happened.
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let secret = signing_secret();
    round.configure(Provider::Jira).await;
    let state = state_of(&consent_of(start(&round, Provider::Jira).await));
    let first = round
        .connectors
        .verify(Provider::Jira, &secret, &state, SUBJECT, NOW)
        .expect("the state verifies");
    assert!(
        round
            .connectors
            .spend(Provider::Jira, &first)
            .await
            .expect("the nonce store answers")
            .is_some(),
        "the first spend must succeed"
    );
    let replayed = round
        .connectors
        .verify(Provider::Jira, &secret, &state, SUBJECT, NOW)
        .expect("a replayed state still carries a valid signature");
    assert!(
        round
            .connectors
            .spend(Provider::Jira, &replayed)
            .await
            .expect("the nonce store answers")
            .is_none(),
        "a spent nonce was spendable twice; a replayed callback lands a second grant"
    );
    round.cleanup().await;
}

#[tokio::test]
async fn an_unconfigured_provider_starts_nothing() {
    // The value-not-error arm: an operator who has not set a connector up is
    // not a failure, and the caller renders `UZ-CONN-001` for it. Nothing is
    // seeded here, which is the whole fixture.
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let started = start(&round, Provider::Jira).await;
    assert!(
        matches!(started, Started::NotConfigured),
        "an unconfigured provider answered a consent screen"
    );

    round.cleanup().await;
}

/// The vendor has already let the person go, so their connection goes too, even
/// when the app was retired while they were on its page.
#[tokio::test]
async fn an_unsubscribe_lands_after_its_app_is_retired() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let entry = native_entry(Provider::Pushover);
    let pushover = publish_app(&round.lane, entry.clone()).await;
    round.configure(pushover).await;
    round
        .seal_tenant(&round.tenant, pushover.grant_key(), b"{}")
        .await;
    let (_consent, spent) = begin(&round, pushover).await;
    let retired = serde_json::json!({"retired": true});
    publish_app(&round.lane, with(entry, &retired)).await;

    let returned = Finishing {
        admin: &round.admin,
        provider: pushover,
        spent: &spent,
        code: "",
        location: None,
        installation_id: None,
        user_key: None,
        unsubscribed: true,
        redirect_uri: REDIRECT_URI,
        api_base_url: API_BASE_URL,
        secret: &signing_secret(),
    };
    let landed = round.connectors.finish(returned, NOW).await;
    assert_eq!(landed.expect("a disconnect"), Landed::Disconnected);
    let held = round
        .vault
        .tenant_load_with_kind(&round.tenant, pushover.grant_key());
    assert!(held.await.expect("the vault read runs").is_none());
    round.drop_private().await;
}

/// The consent screen a started connect answers with.
fn consent_of(started: Started) -> String {
    match started {
        Started::Consent(url) => Some(url),
        Started::NotConfigured | Started::Unlisted => None,
    }
    .expect("a configured provider answers a consent screen")
}

/// One string field of a sealed handle.
pub(super) fn field_of<'g>(grant: &'g serde_json::Value, name: &str) -> Option<&'g str> {
    grant.get(name).and_then(serde_json::Value::as_str)
}

/// Presses Connect for `provider` in this round's workspace.
pub(super) async fn start(round: &Round, provider: Provider) -> Started {
    let starting = Starting {
        admin: &round.admin,
        tenant: &round.tenant,
        provider,
        subject: SUBJECT,
        redirect_uri: REDIRECT_URI,
        secret: &signing_secret(),
    };
    round
        .connectors
        .start(starting, NOW)
        .await
        .expect("a connect starts")
}

/// The consent address a person is sent to, and the receipt for coming back.
pub(super) async fn begin(round: &Round, provider: Provider) -> (url::Url, Spent) {
    let consent = consent_of(start(round, provider).await);
    let verified = round
        .connectors
        .verify(
            provider,
            &signing_secret(),
            &state_of(&consent),
            SUBJECT,
            NOW,
        )
        .expect("this deployment's own state verifies for its own starter");
    let spent = round
        .connectors
        .spend(provider, &verified)
        .await
        .expect("the nonce store answers")
        .expect("a freshly minted nonce has not been spent");
    let consent = url::Url::parse(&consent).expect("the consent URL parses");
    (consent, spent)
}

/// The person coming back with a code, or with the key a subscription answers.
pub(super) async fn land(
    round: &Round,
    provider: Provider,
    spent: &Spent,
    location: Option<&str>,
) -> Landed {
    let user_key = SecretString::new(USER_KEY.to_owned());
    let finishing = Finishing {
        admin: &round.admin,
        provider,
        spent,
        code: CODE,
        location,
        installation_id: None,
        user_key: Some(&user_key),
        unsubscribed: false,
        redirect_uri: REDIRECT_URI,
        api_base_url: API_BASE_URL,
        secret: &signing_secret(),
    };
    round
        .connectors
        .finish(finishing, NOW)
        .await
        .expect("the loopback vendor answers a redeemable code")
}

pub(super) async fn connect_provider(
    round: &Round,
    provider: Provider,
    location: Option<&str>,
) -> url::Url {
    round.configure(provider).await;
    reconnect_provider(round, provider, location).await
}

pub(super) async fn reconnect_provider(
    round: &Round,
    provider: Provider,
    location: Option<&str>,
) -> url::Url {
    let (consent, spent) = begin(round, provider).await;
    let landed = land(round, provider, &spent, location).await;
    assert_eq!(landed, Landed::Connected);
    consent
}
