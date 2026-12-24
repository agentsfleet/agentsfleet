//! An app connects as its row lists it: where a person is sent, what they are
//! asked for, where the code is redeemed and what the connection is called.
//!
//! The vendors here answer over TLS at the addresses the rows list and nothing
//! is pinned, so a code redeemed anywhere else reaches nobody and the connect
//! fails. On the shared lane the rows are the ones the apps playbook published,
//! so an edited list is held to this with no edit here.

use std::collections::{BTreeMap, BTreeSet};

use af_core::test_util::trace::Capture;
use af_egress::testing::upstream::{Reply, Route, Upstream};
use afd_connector::Catalogued;
use afd_connector::grant::Forgotten;
use afd_connector::registry::test_apps::{app_entry, native_entry, publish_app, publish_row, with};
use reqwest::Method;
use serde_json::{Value, json};

use super::cases::{begin, connect_provider, field_of, land, reconnect_provider, start};
use super::*;

/// Where a code from Zoho's European data centre is redeemed, whatever its row
/// says.
const ZOHO_EUROPE: &str = "https://accounts.zoho.eu/oauth/v2/token";

/// Every published app by id, as the table holds it.
async fn published(lane: &TestDatabase) -> BTreeMap<String, Value> {
    let database = lane.open(DbRole::Api, &[]).await;
    let mut connection = database.acquire().await.expect("a pooled connection");
    let rows: Vec<(String, Value)> =
        sqlx::query_as("SELECT provider, manifest FROM connector.apps")
            .fetch_all(&mut *connection)
            .await
            .expect("the published apps read");
    rows.into_iter().collect()
}

/// `address` answering `body` to `method`.
fn route(method: Method, address: &str, body: &Value) -> Route {
    let url = url::Url::parse(address).expect("a vendor address parses");
    let host = url.host_str().expect("a vendor address names a host");
    let reply = Reply::json(200, body);
    Route::new(host.to_owned().leak(), method, url.path(), vec![reply])
}

/// What every vendor answers a code or a key with. Each app reads its own part.
fn granted(account: &Uuid7) -> Value {
    json!({
        "ok": true, "status": 1, "token_type": "Bearer", "expires_in": 3600,
        "access_token": "fixture-access", "refresh_token": "fixture-refresh",
        "bot_user_id": "U0FIXTURE", "team": {"id": account, "name": "Fixture"},
    })
}

/// Where `row` says a code is redeemed, or a key is checked.
fn redeemed_at(row: &Value) -> &str {
    field_of(row, "token_url")
        .or_else(|| field_of(row, "validate_url"))
        .expect("a row lists where a connect finishes")
}

/// Each vendor in `rows`, answering at its listed address and at the two calls
/// GitHub and Jira need after it.
async fn vendors(rows: &[(Provider, &Value)]) -> Upstream {
    let account = mint_id();
    let digits = account.as_str().rsplit('-').next().unwrap_or_default();
    let installation = u64::from_str_radix(digits, 16).expect("an id ends in hex digits");
    let granted = granted(&account);
    let mut routes: Vec<Route> = rows
        .iter()
        .map(|(_, row)| route(Method::POST, redeemed_at(row), &granted))
        .collect();
    routes.extend([
        route(Method::POST, ZOHO_EUROPE, &granted),
        route(
            Method::GET,
            "https://api.github.com/user/installations",
            &json!({"installations": [{"id": installation}]}),
        ),
        route(
            Method::GET,
            "https://api.atlassian.com/oauth/token/accessible-resources",
            &json!([{"id": account, "name": "Fixture", "url": "https://fixture.atlassian.net"}]),
        ),
    ]);
    Upstream::serve(routes).await
}

/// Where the vendors were handed this round's code or key since the last look.
fn redemptions(vendors: &Upstream) -> Vec<String> {
    vendors
        .seen()
        .into_iter()
        .filter(|seen| seen.body.contains(CODE) || seen.body.contains(USER_KEY))
        .map(|seen| format!("https://{}{}", seen.host, seen.path))
        .collect()
}

/// The person was sent to the row's address and asked for the row's permissions
/// and parameters, and nothing else.
fn assert_sent_as_listed(row: &Value, consent: &url::Url) {
    let mut address = consent.clone();
    address.set_query(None);
    let asked: Vec<(String, String)> = consent.query_pairs().into_owned().collect();
    if let Some(subscribe) = field_of(row, "subscribe_url") {
        let expected = format!("{}/roundtrip-code", subscribe.trim_end_matches('/'));
        assert_eq!(address.as_str(), expected);
        let names: Vec<&str> = asked.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["success", "failure"]);
        return;
    }

    let listed = |field| row.get(field).cloned().unwrap_or_default();
    let scopes: Vec<String> = serde_json::from_value(listed("scopes")).expect("scopes");
    let extra: BTreeMap<String, String> =
        serde_json::from_value(listed("authorize_params")).expect("parameters");
    let separator = field_of(row, "scope_separator").expect("a separator");
    let state = parameter(consent.as_str(), "state").expect("a state");
    let expected: Vec<(String, String)> = [
        ("response_type", "code".to_owned()),
        ("client_id", "roundtrip-client".to_owned()),
        ("scope", scopes.join(separator)),
        ("redirect_uri", REDIRECT_URI.to_owned()),
        ("state", state),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(name, value)| (name.to_owned(), value))
    .chain(extra)
    .collect();
    assert_eq!(Some(address.as_str()), field_of(row, "authorize_url"));
    assert_eq!(asked, expected);
}

/// This workspace's card for `id`, as the dashboard would list it.
pub(super) async fn card(round: &Round, id: &str) -> Option<Catalogued> {
    round
        .connectors
        .catalogue(Some(&round.admin), &round.workspace)
        .await
        .expect("the published apps list")
        .into_iter()
        .find(|card| card.app.id == id)
}

/// The connection landed and the dashboard shows it under the listed name.
async fn assert_shown_as_listed(round: &Round, provider: Provider, row: &Value) {
    let card = card(round, provider.id()).await.expect("the app lists");
    assert!(card.configured && card.connected, "`{provider}` landed");
    assert_eq!(Some(card.app.name.as_str()), field_of(row, "name"));
    // Linear's answer names no team, so the connection itself goes by the name.
    if provider == Provider::Linear {
        assert_eq!(card.label.as_deref(), field_of(row, "name"));
    }
}

/// One row the daemon could not use would be an app nobody can find.
#[tokio::test]
async fn every_published_row_is_one_the_daemon_lists() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let published = published(&round.lane).await;
    for native in Provider::ALL {
        assert!(published.contains_key(native.id()), "`{native}` has a row");
    }
    let listed = round.connectors.mcp().apps().await.expect("the list reads");
    let listed: BTreeSet<&str> = listed.iter().map(|app| app.id.as_str()).collect();
    for id in published.keys() {
        assert!(listed.contains(id.as_str()), "`{id}` was left out");
    }
    round.cleanup().await;
}

#[tokio::test]
async fn each_app_with_code_of_its_own_connects_as_its_row_lists() {
    let lane = TestDatabase::shared();
    let published = published(&lane).await;
    let rows: Vec<(Provider, &Value)> = Provider::ALL
        .iter()
        .map(|native| (*native, published.get(native.id()).expect("a row")))
        .filter(|(_, row)| row.get("retired") == Some(&json!(false)))
        .collect();
    let vendors = vendors(&rows).await;
    let client = vendors.client();
    let round = Round::dialling(lane, client.clone(), Exchange::new(client)).await;

    for (provider, row) in rows {
        round.configure(provider).await;
        let europe = (provider == Provider::Zoho).then_some((Some("eu"), ZOHO_EUROPE));
        for (location, address) in std::iter::once((None, redeemed_at(row))).chain(europe) {
            let consent = reconnect_provider(&round, provider, location).await;
            assert_sent_as_listed(row, &consent);
            assert_eq!(redemptions(&vendors), [address], "`{provider}`");
            assert_shown_as_listed(&round, provider, row).await;
        }
    }
    round.connectors.shutdown_webhooks().await;
    round.cleanup().await;
}

/// The person's consent and the code they bring back each read the row as it is
/// at that moment, on a daemon nobody restarted.
#[tokio::test]
async fn an_edited_row_is_what_the_next_connect_uses() {
    let first = native_entry(Provider::Linear);
    let edited = with(
        first.clone(),
        &json!({
            "name": "Linear Cloud",
            "authorize_url": "https://edited.example.com/consent",
            "token_url": "https://edited.example.com/token",
            "scopes": ["read", "write"],
            "scope_separator": " ",
            "authorize_params": {"prompt": "consent"},
        }),
    );
    let linear = Provider::Linear;
    let vendors = vendors(&[(linear, &first), (linear, &edited)]).await;
    let client = vendors.client();
    let (lane, _migrator) = private_lane().await;
    let round = Round::dialling(lane, client.clone(), Exchange::new(client)).await;
    round.configure(linear).await;

    publish_app(&round.lane, first.clone()).await;
    let (consent, under_way) = begin(&round, linear).await;
    assert_sent_as_listed(&first, &consent);
    publish_app(&round.lane, edited.clone()).await;
    let landed = land(&round, linear, &under_way, None).await;
    assert_eq!(landed, Landed::Connected);
    assert_eq!(redemptions(&vendors), [redeemed_at(&edited)]);

    let consent = reconnect_provider(&round, linear, None).await;
    assert_sent_as_listed(&edited, &consent);
    assert_shown_as_listed(&round, linear, &edited).await;
    round.drop_private().await;
}

/// An operator may publish the list before the release that knows a new entry.
/// That app waits for the release; every other one lists and reaches its fleets.
#[tokio::test]
async fn a_row_this_daemon_cannot_use_costs_that_app_alone() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    for id in ["quiet-heron-mcp", "early-lark-mcp"] {
        let app = publish_app(&round.lane, app_entry(id)).await;
        connect_provider(&round, app, None).await;
    }
    let signed_in_anew = json!({"client_auth": "private_key_jwt"});
    let ahead = with(app_entry("early-lark-mcp"), &signed_in_anew);
    publish_row(&round.lane, &ahead).await;
    let unknown = with(native_entry(Provider::Slack), &json!({"id": "dropbox"}));
    publish_row(&round.lane, &unknown).await;

    let servers = round.connectors.mcp();
    let capture = Capture::install();
    let listed = servers.apps().await.expect("the list reads");
    let left_out: Vec<String> = capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some("app_row_unusable"))
        .filter_map(|event| event.field("app").map(str::to_owned))
        .collect();
    drop(capture);
    assert_eq!(left_out, ["dropbox", "early-lark-mcp"]);
    let listed: Vec<&str> = listed.iter().map(|app| app.id.as_str()).collect();
    assert_eq!(listed, ["quiet-heron-mcp"]);

    let ready = servers.list_enabled(&round.workspace).await;
    let ready = ready.expect("the fleet's servers read");
    let ready: Vec<&str> = ready.iter().map(|server| server.slug.as_str()).collect();
    assert_eq!(ready, ["quiet-heron-mcp"]);
    let resolved = servers.resolve("early-lark-mcp").await.expect("a read");
    assert_eq!(resolved, None);
    round.drop_private().await;
}

/// A daemon whose list was never published still serves whoever is connected to
/// an app it has code for. Only connecting one needs the row.
#[tokio::test]
async fn a_connection_needs_no_row_and_a_new_one_does() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    let (connectors, workspace) = (&round.connectors, &round.workspace);
    let slack = Provider::Slack;
    round
        .grants()
        .land(workspace, slack, &disconnect::grant("T0UNLISTED"), NOW)
        .await
        .expect("an earlier connect landed");

    let held = connectors.connection(workspace, slack).await;
    assert!(held.expect("the status reads").is_some());
    let bot = connectors.bot_identity(workspace, slack).await;
    assert!(bot.expect("the reply's token reads").is_some());
    assert!(matches!(start(&round, slack).await, Started::Unlisted));
    let forgotten = connectors.forget(workspace, slack).await;
    assert_eq!(forgotten.expect("a disconnect"), Forgotten::Disconnected);
    round.drop_private().await;
}

/// Retiring an app stops a new connect at once, one under way included, and
/// strands no connection already made.
#[tokio::test]
async fn a_retired_app_takes_nobody_new_and_keeps_who_it_has() {
    let vendor = FakeAtlassian::serving().await;
    let (round, migrator) = Round::create_private(&vendor).await;
    drop(migrator);
    for entry in [app_entry("quiet-heron-mcp"), native_entry(Provider::Linear)] {
        let app = publish_app(&round.lane, entry.clone()).await;
        connect_provider(&round, app, None).await;
        let (_consent, under_way) = begin(&round, app).await;

        let entry = with(entry, &json!({"retired": true}));
        let retired = publish_app(&round.lane, entry).await;
        let started = start(&round, retired).await;
        assert!(matches!(started, Started::NotConfigured), "`{app}`");
        let landed = land(&round, retired, &under_way, None).await;
        assert_eq!(landed, Landed::NotConfigured, "`{app}`");
        let held = card(&round, app.id()).await.expect("it is still held");
        assert!(held.connected && !held.configured, "`{app}`");

        let forgotten = round.connectors.forget(&round.workspace, retired).await;
        assert_eq!(forgotten.expect("a disconnect"), Forgotten::Disconnected);
        assert_eq!(card(&round, app.id()).await, None, "`{app}`");
    }
    round.drop_private().await;
}
