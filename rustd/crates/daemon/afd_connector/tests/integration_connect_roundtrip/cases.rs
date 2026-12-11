//! The verbs, driven over the deployment the parent stood up.

use super::*;
use afd_connector::mcp::{AuthKind, McpEndpointUrl, McpServerPatch, McpSlug, NewMcpServer};

#[tokio::test]
async fn a_jira_connect_lands_a_grant_naming_the_site_it_was_scoped_to() {
    let vendor = FakeAtlassian::serving_with_token("a".repeat(afd_vault::MAX_DATA_BYTES + 1)).await;
    let round = Round::create(&vendor).await;
    round.configure_jira().await;
    let now = NOW;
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
                now,
            )
            .await
            .expect("a configured provider starts"),
    );

    let verified = round
        .connectors
        .verify(Provider::Jira, &secret, &state_of(&consent), SUBJECT, now)
        .expect("this deployment's own state verifies for its own starter");
    let spent = round
        .connectors
        .spend(Provider::Jira, &verified)
        .await
        .expect("the nonce store answers")
        .expect("a freshly minted nonce has not been spent");

    let landed = round
        .connectors
        .finish(
            Finishing {
                admin: &round.admin,
                provider: Provider::Jira,
                spent: &spent,
                code: CODE,
                location: None,
                installation_id: None,
                redirect_uri: REDIRECT_URI,
            },
            now,
        )
        .await
        .expect("the loopback vendor answers a redeemable code");
    assert_eq!(landed, Landed::Connected);

    // The handoff, asserted where it lands rather than where it is passed.
    let grant = round.landed_grant().await;
    assert_eq!(field_of(&grant, "integration"), Some("jira"));
    assert_eq!(field_of(&grant, "access_token"), None);
    assert_eq!(
        field_of(&grant, "refresh_token"),
        Some(vendor::REFRESH_TOKEN)
    );
    // The second call's whole purpose: a grant that skipped it names no site.
    assert_eq!(field_of(&grant, "cloud_id"), Some(vendor::CLOUD_ID));
    assert_eq!(field_of(&grant, "site_url"), Some(vendor::SITE_URL));
    assert_eq!(field_of(&grant, "label"), Some(vendor::SITE_NAME));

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
    round.configure_jira().await;
    let now = NOW;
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
                now,
            )
            .await
            .expect("a configured provider starts"),
    );
    let state = state_of(&consent);

    let first = round
        .connectors
        .verify(Provider::Jira, &secret, &state, SUBJECT, now)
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

    // The SAME state, presented again: it still verifies — the signature did
    // not change — and that is exactly why the nonce is a separate question.
    let replayed = round
        .connectors
        .verify(Provider::Jira, &secret, &state, SUBJECT, now)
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
///
/// An `Option` rather than a `let ... else { panic! }`: the two read the same
/// at the call site, and this one does not trade the indexing lint for the
/// panic one.
fn consent_of(started: Started) -> String {
    match started {
        Started::Consent(url) => Some(url),
        Started::NotConfigured => None,
    }
    .expect("a configured provider answers a consent screen")
}

/// One string field of a sealed handle.
///
/// `get` rather than indexing, which also tells an ABSENT field from one
/// carrying the wrong value — the distinction every assertion above makes.
fn field_of<'g>(grant: &'g serde_json::Value, name: &str) -> Option<&'g str> {
    grant.get(name).and_then(serde_json::Value::as_str)
}

#[tokio::test]
async fn hosted_connections_seal_rotate_and_disconnect_in_the_workspace() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    for provider in [Provider::NotionMcp, Provider::SentryMcp] {
        connect_hosted(&round, provider).await;
        let servers = round.connectors.mcp();
        let rows = servers
            .list(&round.workspace)
            .await
            .expect("read MCP connections");
        assert_eq!(rows.len(), 1);
        let server = rows.first().expect("hosted server");
        assert!(!server.enabled);
        let detach = McpServerPatch {
            auth_kind: Some(AuthKind::None),
            secret_name: Some(None),
            expected_version: Some(server.resource_version),
            ..McpServerPatch::default()
        };
        let refused = servers
            .update(&round.workspace, &server.id, detach, NOW)
            .await
            .expect_err("generic settings cannot detach a hosted grant");
        assert_eq!(refused.code(), af_core::error_code::INVALID_REQUEST);
        assert_eq!(
            servers
                .get(&round.workspace, &server.id)
                .await
                .expect("read after refused edit"),
            *server
        );
        let refusal = servers
            .delete(&round.workspace, &server.id)
            .await
            .expect_err("disconnect hosted providers through Connected apps");
        assert_eq!(refusal.code(), af_core::error_code::INVALID_REQUEST);
        assert_eq!(
            server.endpoint_url.as_str(),
            provider.mcp_resource().expect("hosted endpoint")
        );
        let count = vendor.refreshes();
        servers
            .refresh_credential(&round.workspace, Some(provider.grant_key()), NOW)
            .await
            .expect("fresh token");
        assert_eq!(vendor.refreshes(), count);
        let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
        let refresh =
            || servers.refresh_credential(&round.workspace, Some(provider.grant_key()), later);
        let (first, second) = tokio::join!(refresh(), refresh());
        first.expect("first caller resumes");
        second.expect("second caller resumes");
        assert_eq!(
            vendor.refreshes(),
            count + 1,
            "one exchange for the expired workspace grant"
        );
        let bytes = round
            .vault
            .find(&round.workspace, provider.grant_key())
            .await
            .expect("read vault")
            .expect("sealed grant");
        let grant: serde_json::Value = serde_json::from_slice(bytes.expose()).expect("grant");
        assert_eq!(
            grant
                .get("refresh_token")
                .and_then(serde_json::Value::as_str),
            Some(vendor::REFRESH_TOKEN)
        );
        assert!(
            grant
                .get("expires_at_ms")
                .and_then(serde_json::Value::as_i64)
                .expect("expiry")
                > later.as_millisecond()
        );
        round
            .connectors
            .forget(&round.workspace, provider)
            .await
            .expect("disconnect");
        let missing = servers
            .refresh_credential(&round.workspace, Some(provider.grant_key()), later)
            .await
            .expect_err("a disconnected grant cannot refresh");
        assert_eq!(missing.code(), af_core::error_code::MCP_SECRET_NOT_FOUND);
        assert_eq!(vendor.refreshes(), count + 1);
        assert_eq!(servers.list(&round.workspace).await.expect("list").len(), 0);
        assert!(
            round
                .vault
                .find(&round.workspace, provider.grant_key())
                .await
                .expect("check vault")
                .is_none()
        );
    }
    round.drop_private().await;
}

async fn connect_hosted(round: &Round, provider: Provider) {
    let url = connect_provider(round, provider, None).await;
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "code_challenge_method" && value == "S256")
    );
    assert!(
        url.query_pairs().any(
            |(key, value)| key == "resource" && Some(value.as_ref()) == provider.mcp_resource()
        )
    );
}

pub(super) async fn connect_provider(
    round: &Round,
    provider: Provider,
    location: Option<&str>,
) -> url::Url {
    round
        .seal_into(&round.admin, &provider.app_key(), JIRA_APP_BAG.as_bytes())
        .await;
    let secret = signing_secret();
    let consent = consent_of(
        round
            .connectors
            .start(
                Starting {
                    admin: &round.admin,
                    workspace: &round.workspace,
                    provider,
                    subject: SUBJECT,
                    redirect_uri: REDIRECT_URI,
                    secret: &secret,
                },
                NOW,
            )
            .await
            .expect("start"),
    );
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
    round
        .connectors
        .finish(
            Finishing {
                admin: &round.admin,
                provider,
                spent: &spent,
                code: CODE,
                location,
                installation_id: None,
                redirect_uri: REDIRECT_URI,
            },
            NOW,
        )
        .await
        .expect("land");
    url::Url::parse(&consent).expect("consent URL")
}

#[tokio::test]
async fn failed_hosted_refresh_preserves_the_grant_and_success_can_reuse_the_refresh_token() {
    const REPLIES: &[(&str, &str)] = &[
        ("400 Bad Request", r#"{"error":"invalid_grant"}"#),
        ("200 OK", "invalid JSON"),
        ("200 OK", r#"{"expires_in":3600}"#),
        (
            "200 OK",
            r#"{"access_token":"renewed-access","token_type":"Bearer","expires_in":3600}"#,
        ),
    ];
    let vendor =
        FakeAtlassian::with_refresh_replies(vendor::ACCESS_TOKEN.to_owned(), REPLIES).await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let provider = Provider::NotionMcp;
    connect_hosted(&round, provider).await;
    let read_grant = async || {
        let bytes = round
            .vault
            .find(&round.workspace, provider.grant_key())
            .await
            .expect("read vault")
            .expect("sealed grant");
        serde_json::from_slice::<serde_json::Value>(bytes.expose()).expect("grant JSON")
    };
    let original = read_grant().await;
    let servers = round.connectors.mcp();
    let later = af_core::clock::after(NOW, std::time::Duration::from_hours(24));
    let refresh =
        || servers.refresh_credential(&round.workspace, Some(provider.grant_key()), later);
    for _response in REPLIES.iter().take(3) {
        let error = refresh().await.expect_err("unusable exchange");
        assert_eq!(error.code(), af_core::error_code::MCP_PROBE_FAILED);
        assert_eq!(read_grant().await, original);
    }
    refresh()
        .await
        .expect("valid access token without a replacement refresh token");
    let renewed = read_grant().await;
    assert_eq!(field_of(&renewed, "access_token"), Some("renewed-access"));
    assert_eq!(
        field_of(&renewed, "refresh_token"),
        Some(vendor::REFRESH_TOKEN)
    );
    assert_eq!(vendor.refreshes(), REPLIES.len());
    round.drop_private().await;
}

#[tokio::test]
async fn a_hosted_refresh_failure_only_withholds_that_server_from_the_fleet() {
    let vendor = FakeAtlassian::with_refresh_replies(
        vendor::ACCESS_TOKEN.to_owned(),
        &[
            ("503 Service Unavailable", "{}"),
            (
                "200 OK",
                r#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#,
            ),
        ],
    )
    .await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    connect_hosted(&round, Provider::NotionMcp).await;
    let servers = round.connectors.mcp();
    let mut existing = servers
        .list(&round.workspace)
        .await
        .expect("list hosted connection");
    let notion = existing.pop().expect("new Notion server");
    servers
        .update(
            &round.workspace,
            &notion.id,
            McpServerPatch {
                enabled: Some(true),
                expected_version: Some(notion.resource_version),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect("make Notion available to fleets");
    servers
        .create(
            &round.workspace,
            NewMcpServer {
                slug: McpSlug::parse("docs").expect("slug"),
                display_name: "Docs".to_owned(),
                endpoint_url: McpEndpointUrl::parse("https://docs.example.com/mcp")
                    .expect("endpoint"),
                auth_kind: AuthKind::None,
                auth_header: None,
                secret_name: None,
                enabled: true,
            },
            NOW,
        )
        .await
        .expect("register independent docs server");

    let ready_slugs = async || {
        let ready = servers
            .list_enabled(&round.workspace)
            .await
            .expect("fleet policy inputs");
        let mut slugs: Vec<_> = ready.into_iter().map(|server| server.slug).collect();
        slugs.sort();
        slugs
    };
    assert_eq!(ready_slugs().await, ["docs"]);
    assert_eq!(ready_slugs().await, ["docs", notion.slug.as_str()]);
    assert_eq!(vendor.refreshes(), 2);
    round.drop_private().await;
}
