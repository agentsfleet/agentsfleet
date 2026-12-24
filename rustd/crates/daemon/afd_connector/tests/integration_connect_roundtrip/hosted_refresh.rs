//! Hosted MCP rotation with a cancelled owner, expired credentials, and provider failures.

use super::cases::field_of;
use super::hosted_mcp::connect_hosted;
use super::*;
use afd_connector::mcp::{
    AuthKind, CLAIM_HOSTED_REFRESH, McpEndpointUrl, McpSlug, NewMcpServer, RELEASE_HOSTED_REFRESH,
};
use afd_connector::registry::test_apps::{app_entry, publish_app};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::{Child, Command};

#[tokio::test]
async fn another_replica_waits_for_the_refresh_owner_and_recovers_an_abandoned_claim() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    let provider = publish_app(&round.lane, app_entry("notion-mcp")).await;
    connect_hosted(&round, provider).await;
    let later = af_core::clock::after(NOW, Duration::from_hours(24));
    let mut owner = claim_in_child(&round, provider).await;
    let mut conn = migrator.acquire().await.expect("claimant");
    let current: jiff_sqlx::Timestamp = sqlx::query_scalar(
        "SELECT refresh_expires_at FROM connector.mcp_servers WHERE workspace_id = $1 AND name = $2",
    )
    .bind(&round.workspace).bind(provider.id()).fetch_one(conn.as_mut()).await.expect("active lease");
    assert_eq!(vendor.refreshes(), 0);
    let other = round.connectors.mcp();
    let recovery = {
        let waiting = other.refresh_credential(&round.workspace, Some(provider.id()), later);
        tokio::pin!(waiting);
        tokio::time::timeout(Duration::from_millis(100), &mut waiting)
            .await
            .expect_err("wait while another worker owns the grant");
        assert_eq!(vendor.refreshes(), 0);
        owner
            .kill()
            .await
            .expect("kill and reap the claiming process");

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
        .refresh_credential(&round.workspace, Some(provider.id()), later)
        .await
        .expect("the recovered token is fresh");
    assert_eq!(vendor.refreshes(), 1);
    drop(migrator);
    round.drop_private().await;
}

async fn claim_in_child(round: &Round, provider: Provider) -> Child {
    let mut worker = Command::new("bun")
        .args([
            "-e",
            r#"
                const db = new Bun.SQL(Bun.env.TEST_REFRESH_DB);
                const rows = await db.unsafe(Bun.env.TEST_REFRESH_CLAIM, [
                    Bun.env.TEST_REFRESH_WORKSPACE, Bun.env.TEST_REFRESH_PROVIDER, "30 seconds"
                ]);
                if (rows.length !== 1) process.exit(1);
                console.log("claimed");
                process.stdin.resume();
            "#,
        ])
        .env("TEST_REFRESH_CLAIM", CLAIM_HOSTED_REFRESH)
        .env("TEST_REFRESH_DB", round.lane.url())
        .env("TEST_REFRESH_WORKSPACE", round.workspace.as_str())
        .env("TEST_REFRESH_PROVIDER", provider.id())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("start lease owner");
    let stdout = worker.stdout.take().expect("worker stdout");
    let mut lines = BufReader::new(stdout).lines();
    let claimed = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .is_ok_and(|line| line.is_ok_and(|value| value.as_deref() == Some("claimed")));
    if !claimed {
        worker.kill().await.expect("reap a failed claimant");
    }
    assert!(claimed, "the worker committed a lease");
    worker
}

async fn assert_stale_release_refused(
    conn: &mut sqlx::PgConnection,
    workspace: &Uuid7,
    name: &str,
    stale: jiff_sqlx::Timestamp,
) {
    let replacement: jiff_sqlx::Timestamp = sqlx::query_scalar(CLAIM_HOSTED_REFRESH)
        .bind(workspace)
        .bind(name)
        .bind(sqlx::postgres::types::PgInterval::try_from(Duration::from_secs(1)).expect("lease"))
        .fetch_one(&mut *conn)
        .await
        .expect("replacement claim");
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
    let later = af_core::clock::after(NOW, Duration::from_hours(24));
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
    connect_hosted(round, provider).await;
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
