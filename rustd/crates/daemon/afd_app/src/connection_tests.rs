#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use jiff::Timestamp;
use serde_json::json;

use super::{hosted_mcp_slugs, rows};
use crate::mcp::{AuthKind, McpServerRecord};
use crate::provider::Provider;
use crate::registry::test_apps::{app_entry, native_app, native_entry, read, with};
use crate::{App, Connection};

/// The rows of the six apps with code of their own.
fn apps() -> Vec<&'static App> {
    Provider::ALL.iter().copied().map(native_app).collect()
}

fn server(slug: &str, endpoint_url: &str, secret_name: Option<&str>) -> McpServerRecord {
    let id = Uuid7::parse("01900000-0000-7000-8000-000000000001").expect("fixed uuid");
    McpServerRecord {
        id: id.clone(),
        tenant_id: id,
        slug: slug.to_owned(),
        display_name: slug.to_owned(),
        endpoint_url: endpoint_url.to_owned(),
        auth_kind: AuthKind::BearerSecret,
        secret_name: secret_name.map(str::to_owned),
        auth_header: None,
        enabled: true,
        cached_tool_count: 0,
        last_probed_at: None,
        last_probe_error: None,
        resource_version: 1,
        created_at: Timestamp::UNIX_EPOCH,
        updated_at: Timestamp::UNIX_EPOCH,
    }
}

/// Every published app lists, however little is held.
///
/// The load-bearing case: a dashboard renders its cards from this and from
/// no hard-coded list, so a catalogue that omitted the unconfigured
/// providers would leave an operator with no card to discover them from —
/// and no way to learn that connecting one needs a deployment change.
#[test]
fn a_deployment_holding_nothing_still_lists_every_app() {
    let none = BTreeSet::new();

    let catalogue = rows(&apps(), &none, &BTreeMap::new());

    assert_eq!(catalogue.len(), apps().len());
    assert!(
        catalogue
            .iter()
            .all(|row| !row.configured && !row.connected),
    );
}

/// The two columns are read from their own sets and do not bleed.
///
/// `configured` is the deployment's fact and `connected` the workspace's,
/// so a workspace that connected Slack must not make Jira's app look
/// configured — and a configured app must not read as connected, which is
/// the pairing a person acts on when they press Connect.
#[test]
fn the_configured_and_connected_columns_come_from_their_own_sets() {
    let configured = BTreeSet::from([Provider::Slack, Provider::Jira]);
    let connected = BTreeMap::from([(
        Provider::Slack,
        Connection {
            label: Some("Support".into()),
        },
    )]);

    let catalogue = rows(&apps(), &configured, &connected);
    let row = |provider| {
        catalogue
            .iter()
            .find(|row| row.app.provider() == provider)
            .expect("every app lists")
    };

    assert!(row(Provider::Slack).configured && row(Provider::Slack).connected);
    assert!(row(Provider::Jira).configured && !row(Provider::Jira).connected);
    assert!(!row(Provider::Linear).configured && !row(Provider::Linear).connected);
}

/// A connection whose app was later unconfigured still reads as connected.
///
/// A real state rather than a contradiction: the grant is in the vault and
/// the fleet can still spend it, and an operator who removed the app bag
/// has broken RECONNECTING, not the existing connection. Collapsing the
/// two columns into one would hide exactly that.
#[test]
fn a_grant_outlives_the_app_bag_it_was_minted_through() {
    let row = rows(
        &apps(),
        &BTreeSet::new(),
        &BTreeMap::from([(Provider::Zoho, Connection { label: None })]),
    )
    .into_iter()
    .find(|row| row.app.provider() == Provider::Zoho)
    .expect("every app lists");

    assert!(row.connected);
    assert!(!row.configured);
}

/// Retiring an app offers it to nobody and hides it from nobody who holds it.
#[test]
fn a_retired_app_lists_only_where_it_is_held_and_cannot_be_connected() {
    let entry = with(native_entry(Provider::Slack), &json!({"retired": true}));
    let retired = read(entry).expect("a retired app is still one");
    let configured = BTreeSet::from([Provider::Slack]);

    assert_eq!(rows(&[retired], &configured, &BTreeMap::new()), []);

    let held = BTreeMap::from([(Provider::Slack, Connection { label: None })]);
    let listed = rows(&[retired], &configured, &held);
    assert_eq!(listed.len(), 1);
    assert!(listed.iter().all(|row| row.connected && !row.configured));
}

/// Hosted MCP slug derivation matches `select_hosted_mcp_servers.sql`: the
/// server's slug must match a hosted app id, its `secret_name` must equal its
/// slug, and its `endpoint_url` must equal the app's published `resource`.
#[test]
fn hosted_mcp_slugs_matches_published_resource_and_secret_name() {
    let hosted = read(app_entry("attio-mcp")).expect("hosted app");
    let resource = hosted.hosted().expect("hosted flow").resource.as_str();
    let published = vec![native_app(Provider::Slack), hosted];
    let servers = vec![
        server("attio-mcp", resource, Some("attio-mcp")),
        server(
            "attio-mcp",
            "https://wrong.example.com/mcp",
            Some("attio-mcp"),
        ),
        server("attio-mcp", resource, Some("mcp:custom-key")),
        server("custom-mcp", resource, Some("custom-mcp")),
        server("slack", resource, Some("slack")),
    ];

    assert_eq!(
        hosted_mcp_slugs(&published, &servers),
        BTreeSet::from(["attio-mcp".to_owned()])
    );
}
