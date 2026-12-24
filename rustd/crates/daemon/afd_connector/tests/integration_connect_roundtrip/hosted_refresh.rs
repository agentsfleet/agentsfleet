//! Hosted MCP rotation with a cancelled owner, expired credentials, and provider failures.

use super::cases::field_of;
use super::hosted_mcp::{HOSTED_APP_BAG, connect_hosted};
use super::*;
use crate::integration_mcp_servers::fixture::StubProbe;
use afd_connector::mcp::{
    AuthKind, CLAIM_HOSTED_REFRESH, McpEndpointUrl, McpSlug, NewMcpServer, RELEASE_HOSTED_REFRESH,
};
use afd_connector::registry::test_apps::{app_entry, publish_app};
use std::time::Duration;

#[tokio::test]
async fn another_replica_waits_for_the_refresh_owner_and_recovers_an_abandoned_claim() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    let provider = publish_app(&round.lane, app_entry("notion-mcp")).await;
    connect_hosted(&round, provider, HOSTED_APP_BAG).await;
    let later = af_core::clock::after(NOW, Duration::from_hours(24));
    let mut conn = migrator.acquire().await.expect("claimant");
    let lease = Duration::from_secs(30);
    let current = claim(conn.as_mut(), &round.workspace, provider.id(), lease).await;
    assert_eq!(vendor.refreshes(), 0);
    let other = round.connectors.mcp();
    let recovery = {
        let waiting = other.refresh_hosted(&round.workspace, provider, later);
        tokio::pin!(waiting);
        tokio::time::timeout(Duration::from_millis(100), &mut waiting)
            .await
            .expect_err("wait while another worker owns the grant");
        assert_eq!(vendor.refreshes(), 0);

        // Advance the abandoned lease without waiting the full production interval.
        sqlx::query(
        "UPDATE connector.mcp_servers SET refresh_expires_at = clock_timestamp() - interval '1 second'
         WHERE workspace_id = $1 AND name = $2 AND refresh_expires_at = $3",
    )
    .bind(&round.workspace).bind(provider.id()).bind(current)
    .execute(conn.as_mut()).await.expect("simulate elapsed lease");
        assert_stale_release_refused(conn.as_mut(), &round.workspace, provider.id(), current).await;
        drop(conn);
        waiting.await
    };
    recovery.expect("the second worker recovers the abandoned claim");
    assert_eq!(vendor.refreshes(), 1);
    other
        .refresh_hosted(&round.workspace, provider, later)
        .await
        .expect("the recovered token is fresh");
    assert_eq!(vendor.refreshes(), 1);
    drop(migrator);
    round.drop_private().await;
}

/// Another worker's lease on the refresh, as the daemon itself takes one.
async fn claim(
    conn: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    name: &str,
    lease: Duration,
) -> jiff_sqlx::Timestamp {
    sqlx::query_scalar(CLAIM_HOSTED_REFRESH)
        .bind(workspace)
        .bind(name)
        .bind(sqlx::postgres::types::PgInterval::try_from(lease).expect("lease"))
        .fetch_one(conn)
        .await
        .expect("a free refresh is claimed")
}

async fn assert_stale_release_refused(
    conn: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    name: &str,
    stale: jiff_sqlx::Timestamp,
) {
    let replacement = claim(conn, workspace, name, Duration::from_secs(1)).await;
    let cleared = sqlx::query(RELEASE_HOSTED_REFRESH)
        .bind(workspace)
        .bind(name)
        .bind(stale)
        .execute(&mut *conn)
        .await
        .expect("stale release");
    assert_eq!(cleared.rows_affected(), 0);
    let cleared = sqlx::query(RELEASE_HOSTED_REFRESH)
        .bind(workspace)
        .bind(name)
        .bind(replacement)
        .execute(conn)
        .await
        .expect("current release");
    assert_eq!(cleared.rows_affected(), 1);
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
    let provider = publish_app(&round.lane, app_entry("notion-mcp")).await;
    connect_hosted(&round, provider, HOSTED_APP_BAG).await;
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
    let later = af_core::clock::after(NOW, Duration::from_hours(24));
    let refresh = || servers.refresh_hosted(&round.workspace, provider, later);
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

    drop(vendor);
    let much_later = af_core::clock::after(later, Duration::from_hours(24));
    let error = servers
        .refresh_hosted(&round.workspace, provider, much_later)
        .await
        .expect_err("nobody answers");
    assert_eq!(error.code(), af_core::error_code::MCP_PROBE_FAILED);
    assert_eq!(read_grant().await, renewed);
    round.drop_private().await;
}

/// The person's own act wins over a renewal already under way: the vendor's
/// late answer neither replaces a newer sign-in nor brings back a removed one.
#[tokio::test]
async fn a_renewal_never_overwrites_what_the_person_did_meanwhile() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let provider = publish_app(&round.lane, app_entry("notion-mcp")).await;
    connect_hosted(&round, provider, HOSTED_APP_BAG).await;
    let later = af_core::clock::after(NOW, Duration::from_hours(24));
    let expiry = |at: Timestamp| at.as_millisecond();
    let fresh = expiry(af_core::clock::after(later, Duration::from_hours(1)));

    let stale = renew_during(&round, &vendor, provider, later, Some(expiry(NOW))).await;
    let error = stale.expect_err("the newer sign-in has expired too");
    assert_eq!(error.code(), af_core::error_code::MCP_PROBE_FAILED);
    renew_during(&round, &vendor, provider, later, Some(fresh))
        .await
        .expect("the newer sign-in is good");
    let kept = round
        .vault
        .find(&round.workspace, provider.grant_key())
        .await
        .expect("read vault")
        .expect("the newer sign-in");
    let kept: serde_json::Value = serde_json::from_slice(kept.expose()).expect("grant JSON");
    assert_eq!(field_of(&kept, "access_token"), Some("newer-access"));

    seal_newer(&round, provider, expiry(NOW)).await;
    renew_during(&round, &vendor, provider, later, None)
        .await
        .expect_err("the person disconnected");
    let gone = round
        .vault
        .find(&round.workspace, provider.grant_key())
        .await;
    assert!(gone.expect("read vault").is_none());
    round.drop_private().await;
}

/// Renews while the person signs in again, with a token that ends at `newer`,
/// or disconnects. The vendor logs a request before it answers, so holding its
/// log holds the answer back until the person is done.
async fn renew_during(
    round: &Round,
    vendor: &FakeAtlassian,
    provider: Provider,
    now: Timestamp,
    newer: Option<i64>,
) -> afd_connector::Result<()> {
    let answer = vendor.requests.lock().await;
    let asked = vendor.refreshes() + 1;
    let servers = round.connectors.mcp();
    let person = async {
        while vendor.refreshes() < asked {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        match newer {
            Some(expires_at) => seal_newer(round, provider, expires_at).await,
            None => forget(round, provider).await,
        }
        drop(answer);
    };
    let (renewed, ()) = tokio::join!(
        servers.refresh_hosted(&round.workspace, provider, now),
        person
    );
    renewed
}

/// The grant a later sign-in leaves in place of the one before it.
async fn seal_newer(round: &Round, provider: Provider, expires_at: i64) {
    forget(round, provider).await;
    let grant = serde_json::json!({
        "access_token": "newer-access",
        "refresh_token": "newer-refresh",
        "expires_at_ms": expires_at,
    });
    let body = grant.to_string();
    round
        .seal_into(&round.workspace, provider.grant_key(), body.as_bytes())
        .await;
}

async fn forget(round: &Round, provider: Provider) {
    let deleted =
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1 AND key_name = $2")
            .bind(&round.workspace)
            .bind(provider.grant_key())
            .execute(
                round
                    .database
                    .acquire()
                    .await
                    .expect("a connection")
                    .as_mut(),
            )
            .await
            .expect("the grant deletes");
    assert_eq!(deleted.rows_affected(), 1);
}

#[tokio::test]
async fn testing_a_connection_renews_its_token_first() {
    const RENEWED: &[(&str, &str)] = &[(
        "200 OK",
        r#"{"access_token":"renewed-access","token_type":"Bearer","expires_in":3600}"#,
    )];
    let vendor =
        FakeAtlassian::with_refresh_replies(vendor::ACCESS_TOKEN.to_owned(), RENEWED).await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let provider = publish_app(&round.lane, app_entry("notion-mcp")).await;
    connect_hosted(&round, provider, HOSTED_APP_BAG).await;
    let probe = Arc::new(StubProbe::new("renewed-access"));
    let servers = round.connectors.clone().with_mcp_probe(probe).mcp();
    let connected = servers.list(&round.workspace).await.expect("list");
    let later = af_core::clock::after(NOW, Duration::from_hours(24));
    let server = connected.first().expect("the connected app");
    servers
        .probe_record(server, later)
        .await
        .expect("the probe is handed the renewed token");
    assert_eq!(vendor.refreshes(), 1);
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
    let notion_slug = enable_hosted_and_docs(&round).await;
    let servers = round.connectors.mcp();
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
    assert_eq!(ready_slugs().await, ["docs", notion_slug.as_str()]);
    assert_eq!(vendor.refreshes(), 2);
    round.drop_private().await;
}

async fn enable_hosted_and_docs(round: &Round) -> String {
    let provider = publish_app(&round.lane, app_entry("notion-mcp")).await;
    connect_hosted(round, provider, HOSTED_APP_BAG).await;
    let servers = round.connectors.mcp();
    let mut existing = servers
        .list(&round.workspace)
        .await
        .expect("list hosted connection");
    let notion = existing.pop().expect("new Notion server");
    assert!(notion.enabled, "a new connection is open to fleets at once");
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
    notion.slug
}
