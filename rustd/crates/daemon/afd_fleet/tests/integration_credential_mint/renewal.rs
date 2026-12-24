//! A native app's token is renewed at the address its published row names.
//!
//! The vendor is a TLS listener on loopback that the client reaches for its own
//! hosts and no other, so a renewal lands only when it is posted to one of them.

use std::sync::Arc;
use std::time::Duration;

use af_egress::testing::upstream::{Reply, Route, Upstream};
use afd_connector::registry::test_apps::publish_row;
use afd_credential::credential::platform::{OauthApp, Platform};
use afd_credential::credential::{Broker, Minted, Vendors};
use afd_credential::secrets::connector::Registry;
use afd_fleet::run::RunService;
use axum::http::Method;
use jiff::Timestamp;
use serde_json::{Value, json};

use super::rotation::stored;
use super::*;
use crate::requests;

/// The app whose row the edited-address case writes.
const LINEAR: &str = "linear";

/// The form a renewal of the stored `rt-posted` posts.
const FIRST_FORM: &str = "grant_type=refresh_token&refresh_token=rt-posted\
                          &client_id=fixture-client&client_secret=fixture-secret";

/// The token endpoint at `address`, answering with a new access token and a
/// rotated refresh token.
fn token_endpoint(address: &str) -> Route {
    let url = reqwest::Url::parse(address).expect("a token address");
    let host = url.host_str().expect("a host").to_owned().leak();
    let answer = json!({
        "access_token": "at-renewed", "refresh_token": "rt-replacement", "expires_in": 3600,
    });
    let reply = Reply::json(200, &answer);
    Route::new(host, Method::POST, url.path(), vec![reply])
}

/// The address and form of each renewal posted since the last look.
fn posted(vendor: &Upstream) -> Vec<String> {
    let seen = vendor.seen().into_iter();
    seen.map(|post| format!("https://{}{} {}", post.host, post.path, post.body))
        .collect()
}

/// The run plane, renewing `app` through `vendor`.
fn plane(fixtures: &Fixtures, vendor: &Upstream, app: &str) -> RunService {
    let platform = Platform::empty().with_oauth(
        app,
        OauthApp {
            client_id: "fixture-client".to_owned(),
            client_secret: "fixture-secret".to_owned().into(),
        },
    );
    let vendors = Vendors::new(fixtures.database.clone(), platform, vendor.client());
    RunService {
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::new(vendors),
        )),
        ..fixtures.plane()
    }
}

async fn mint(
    plane: &RunService,
    owner: &Bound,
    app: &str,
    now: Timestamp,
) -> afd_fleet::error::Result<Minted> {
    let ask = requests::mint(owner.run.as_str(), 5, app);
    plane.mint(&owner.runner, &ask, now).await
}

/// Renews `app` for a workspace whose handle names `region`, and proves where
/// the grant was posted and that the rotated refresh token was kept.
async fn renews_at_its_address(app: &str, region: Option<&str>) {
    let fixtures = Fixtures::create().await;
    let mut connection = fixtures.database.acquire().await.expect("a connection");
    let published: String =
        sqlx::query_scalar("SELECT manifest->>'token_url' FROM connector.apps WHERE provider = $1")
            .bind(app)
            .fetch_one(&mut *connection)
            .await
            .expect("the lane published this app");
    drop(connection);
    let expected = region.map_or(published, |base| format!("{base}/oauth/v2/token"));
    let vendor = Upstream::serve(vec![token_endpoint(&expected)]).await;
    let owner = bound(&fixtures).await;
    let mut handle = json!({"integration": app, "refresh_token": "rt-posted"});
    if let (Some(base), Some(fields)) = (region, handle.as_object_mut()) {
        fields.insert("accounts_base".to_owned(), base.into());
    }
    seed_handle(&fixtures, &owner.workspace, app, &handle.to_string()).await;

    let plane = plane(&fixtures, &vendor, app);
    let minted = mint(&plane, &owner, app, fixtures.enrolled_at())
        .await
        .expect("a published app renews");

    assert_eq!(minted.token.as_str(), "at-renewed");
    assert_eq!(posted(&vendor), [format!("{expected} {FIRST_FORM}")]);
    let kept = stored(&fixtures, &owner, app).await;
    assert_eq!(
        kept.get("refresh_token").and_then(Value::as_str),
        Some("rt-replacement")
    );
    fixtures.cleanup().await;
}

#[tokio::test]
async fn zoho_with_no_region_renews_at_its_published_address() {
    renews_at_its_address(CONNECTOR_ZOHO, None).await;
}

#[tokio::test]
async fn zoho_in_europe_renews_at_its_own_accounts_server() {
    renews_at_its_address(CONNECTOR_ZOHO, Some("https://accounts.zoho.eu")).await;
}

#[tokio::test]
async fn jira_renews_at_its_published_address() {
    renews_at_its_address("jira", None).await;
}

#[tokio::test]
async fn linear_renews_at_its_published_address() {
    renews_at_its_address(LINEAR, None).await;
}

#[tokio::test]
async fn an_edited_address_is_used_by_the_running_daemon() {
    // A database of its own, because every other suite reads the lane's rows.
    let fixtures = Fixtures::create_isolated().await;
    let lane = fixtures.shared_lane();
    let first = "https://auth.example.com/first";
    let second = "https://auth.example.com/second";
    let vendor = Upstream::serve(vec![token_endpoint(first), token_endpoint(second)]).await;
    let plane = plane(&fixtures, &vendor, LINEAR);
    let owner = bound(&fixtures).await;
    let handle = r#"{"integration":"linear","refresh_token":"rt-posted"}"#;
    seed_handle(&fixtures, &owner.workspace, LINEAR, handle).await;
    let now = fixtures.enrolled_at();

    let refused = mint(&plane, &owner, LINEAR, now)
        .await
        .expect_err("an app nobody published renews nothing");
    assert_eq!(refused.code(), error_code::CRED_BROKER_NOT_CONFIGURED);
    assert_eq!(posted(&vendor), Vec::<String>::new());

    let row = json!({"id": LINEAR, "token_url": first, "retired": false});
    publish_row(&lane, &row).await;
    mint(&plane, &owner, LINEAR, now).await.expect("a renewal");
    assert_eq!(posted(&vendor), [format!("{first} {FIRST_FORM}")]);

    // Retired as well as moved: people stay connected to a retired app.
    let row = json!({"id": LINEAR, "token_url": second, "retired": true});
    publish_row(&lane, &row).await;
    mint(&plane, &owner, LINEAR, now)
        .await
        .expect("a cache hit");
    assert!(posted(&vendor).is_empty(), "a cached token was renewed");

    let expired = af_core::clock::after(now, Duration::from_hours(2));
    mint(&plane, &owner, LINEAR, expired)
        .await
        .expect("a renewal at the edited address");
    let second_form = FIRST_FORM.replace("rt-posted", "rt-replacement");
    assert_eq!(posted(&vendor), [format!("{second} {second_form}")]);
    fixtures.cleanup().await;
}
