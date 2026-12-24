//! Hosted MCP rotation with a cancelled owner, expired credentials, and provider failures.

use super::cases::field_of;
use super::hosted_mcp::{HOSTED_APP_BAG, connect_hosted};
use super::*;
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
