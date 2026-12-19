//! The verbs, driven over the deployment the parent stood up.

use super::*;

#[tokio::test]
async fn a_jira_connect_lands_a_grant_naming_the_site_it_was_scoped_to() {
    let vendor = FakeAtlassian::serving_with_token("a".repeat(afd_vault::MAX_DATA_BYTES + 1)).await;
    let round = Round::create(&vendor).await;
    let landed = finish_jira_connect(&round).await;
    assert_eq!(landed, Landed::Connected);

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
        .grant_handle(&round.workspace, Provider::Jira)
        .await
        .expect("grant handle reads")
        .expect("Jira handle exists");
    assert_eq!(handle.field("cloud_id"), Some(vendor::CLOUD_ID));
    assert_eq!(handle.field("site_url"), Some(vendor::SITE_URL));
    assert_eq!(handle.field("label"), Some(vendor::SITE_NAME));
    let conn = round
        .grants()
        .connection(&round.workspace, Provider::Jira)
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

async fn finish_jira_connect(round: &Round) -> Landed {
    round.configure_jira().await;
    let secret = signing_secret();
    let consent = consent_of(
        round
            .connectors
            .start(
                Starting {
                    admin: &round.admin,
                    workspace: &round.workspace,
                    provider: Provider::Jira,
                    subject: SUBJECT,
                    redirect_uri: REDIRECT_URI,
                    secret: &secret,
                },
                NOW,
            )
            .await
            .expect("a configured provider starts"),
    );
    let verified = round
        .connectors
        .verify(Provider::Jira, &secret, &state_of(&consent), SUBJECT, NOW)
        .expect("this deployment's own state verifies for its own starter");
    let spent = round
        .connectors
        .spend(Provider::Jira, &verified)
        .await
        .expect("the nonce store answers")
        .expect("a freshly minted nonce has not been spent");
    round
        .connectors
        .finish(
            Finishing {
                admin: &round.admin,
                provider: Provider::Jira,
                spent: &spent,
                code: CODE,
                location: None,
                installation_id: None,
                user_key: None,
                unsubscribed: false,
                redirect_uri: REDIRECT_URI,
                api_base_url: API_BASE_URL,
            },
            NOW,
        )
        .await
        .expect("the loopback vendor answers a redeemable code")
}

async fn start_jira_state(round: &Round, secret: &SecretBytes) -> String {
    round.configure_jira().await;
    let starting = Starting {
        admin: &round.admin,
        workspace: &round.workspace,
        provider: Provider::Jira,
        subject: SUBJECT,
        redirect_uri: REDIRECT_URI,
        secret,
    };
    let consent = consent_of(
        round
            .connectors
            .start(starting, NOW)
            .await
            .expect("a configured provider starts"),
    );
    state_of(&consent)
}

#[tokio::test]
async fn a_spent_nonce_cannot_be_spent_again() {
    // The single-use half of the round trip. A state is a bearer value the
    // browser carried, so a replayed callback must not land a second grant —
    // and the nonce is the only thing that says the first one happened.
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let secret = signing_secret();
    let state = start_jira_state(&round, &secret).await;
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
    let secret = signing_secret();

    let started = round
        .connectors
        .start(
            Starting {
                admin: &round.admin,
                workspace: &round.workspace,
                provider: Provider::Jira,
                subject: SUBJECT,
                redirect_uri: REDIRECT_URI,
                secret: &secret,
            },
            NOW,
        )
        .await
        .expect("an unconfigured provider is not a fault");
    assert!(
        matches!(started, Started::NotConfigured),
        "an unconfigured provider answered a consent screen"
    );

    round.cleanup().await;
}

/// The consent screen a started connect answers with.
fn consent_of(started: Started) -> String {
    match started {
        Started::Consent(url) => Some(url),
        Started::NotConfigured => None,
    }
    .expect("a configured provider answers a consent screen")
}

/// One string field of a sealed handle.
pub(super) fn field_of<'g>(grant: &'g serde_json::Value, name: &str) -> Option<&'g str> {
    grant.get(name).and_then(serde_json::Value::as_str)
}

pub(super) async fn connect_provider(
    round: &Round,
    provider: Provider,
    location: Option<&str>,
) -> url::Url {
    round
        .seal_into(&round.admin, &provider.app_key(), JIRA_APP_BAG.as_bytes())
        .await;
    reconnect_provider(round, provider, location).await
}

pub(super) async fn reconnect_provider(
    round: &Round,
    provider: Provider,
    location: Option<&str>,
) -> url::Url {
    let secret = signing_secret();
    let starting = Starting {
        admin: &round.admin,
        workspace: &round.workspace,
        provider,
        subject: SUBJECT,
        redirect_uri: REDIRECT_URI,
        secret: &secret,
    };
    let consent = consent_of(round.connectors.start(starting, NOW).await.expect("start"));
    let verified = round
        .connectors
        .verify(provider, &secret, &state_of(&consent), SUBJECT, NOW)
        .expect("verify");
    let spent = round
        .connectors
        .spend(provider, &verified)
        .await
        .expect("consume")
        .expect("first callback");
    let finishing = Finishing {
        admin: &round.admin,
        provider,
        spent: &spent,
        code: CODE,
        location,
        installation_id: None,
        user_key: None,
        unsubscribed: false,
        redirect_uri: REDIRECT_URI,
        api_base_url: API_BASE_URL,
    };
    round.connectors.finish(finishing, NOW).await.expect("land");
    url::Url::parse(&consent).expect("consent URL")
}
