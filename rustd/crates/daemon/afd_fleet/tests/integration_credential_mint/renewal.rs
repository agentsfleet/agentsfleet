//! A native app's token is renewed at the address its published row names.
//!
//! The vendor is a TLS listener on loopback that the client trusts for one
//! host, so a renewal reaches it only when it is posted to that host.

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use afd_credential::credential::platform::{OauthApp, Platform};
use afd_credential::credential::{Broker, Minted, Vendors};
use afd_credential::secrets::connector::Registry;
use afd_db::config::DbRole;
use afd_fleet::run::RunService;
use axum::http::Uri;
use axum::serve::Listener;
use jiff::Timestamp;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

use super::rotation::stored;
use super::*;
use crate::requests;

/// The app whose row the edited-address case writes.
const LINEAR: &str = "linear";

/// What the vendor answers: a new access token and a rotated refresh token.
const ANSWER: &str =
    r#"{"access_token":"at-renewed","refresh_token":"rt-replacement","expires_in":3600}"#;

/// The form a renewal of the stored `rt-posted` posts.
const FIRST_FORM: &str = "grant_type=refresh_token&refresh_token=rt-posted\
                          &client_id=fixture-client&client_secret=fixture-secret";

/// The token endpoint of one host, recording each `path form` posted to it.
struct Vendor {
    client: reqwest::Client,
    posted: Arc<Mutex<Vec<String>>>,
    serving: tokio::task::JoinHandle<()>,
}

struct Tls {
    socket: TcpListener,
    acceptor: TlsAcceptor,
}

impl Listener for Tls {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (socket, peer) = Listener::accept(&mut self.socket).await;
            if let Ok(stream) = self.acceptor.accept(socket).await {
                return (stream, peer);
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

impl Vendor {
    async fn serving(host: &str) -> Self {
        let socket = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback port");
        let address = socket.local_addr().expect("a bound listener");
        let (root, acceptor) = afd_fleet::test_util::tls::server(host);
        #[expect(
            clippy::disallowed_methods,
            reason = "the fixture pins the vendor's host to its own loopback listener"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .add_root_certificate(root)
            .resolve(host, address)
            .build()
            .expect("a pinned client");
        let posted = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&posted);
        let router = axum::Router::new().fallback(move |uri: Uri, form: String| {
            log.lock()
                .expect("request log")
                .push(format!("{} {form}", uri.path()));
            std::future::ready(ANSWER)
        });
        let serving = tokio::spawn(async move {
            axum::serve(Tls { socket, acceptor }, router)
                .await
                .expect("the vendor serves until dropped");
        });
        Self {
            client,
            posted,
            serving,
        }
    }

    fn posted(&self) -> Vec<String> {
        self.posted.lock().expect("request log").clone()
    }

    /// The run plane, renewing `app` through this vendor.
    fn plane(&self, fixtures: &Fixtures, app: &str) -> RunService {
        let platform = Platform::empty().with_oauth(
            app,
            OauthApp {
                client_id: "fixture-client".to_owned(),
                client_secret: "fixture-secret".to_owned().into(),
            },
        );
        let vendors = Vendors::new(fixtures.database.clone(), platform, self.client.clone());
        RunService {
            broker: Arc::new(Broker::new(
                Arc::new(Registry::default()),
                Arc::new(vendors),
            )),
            ..fixtures.plane()
        }
    }
}

impl Drop for Vendor {
    fn drop(&mut self) {
        self.serving.abort();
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
    let expected = reqwest::Url::parse(&expected).expect("a token address");
    let vendor = Vendor::serving(expected.host_str().expect("a host")).await;
    let owner = bound(&fixtures).await;
    let mut handle = json!({"integration": app, "refresh_token": "rt-posted"});
    if let (Some(base), Some(fields)) = (region, handle.as_object_mut()) {
        fields.insert("accounts_base".to_owned(), base.into());
    }
    seed_handle(&fixtures, &owner.workspace, app, &handle.to_string()).await;

    let plane = vendor.plane(&fixtures, app);
    let minted = mint(&plane, &owner, app, fixtures.enrolled_at())
        .await
        .expect("a published app renews");

    assert_eq!(minted.token.as_str(), "at-renewed");
    assert_eq!(
        vendor.posted(),
        [format!("{} {FIRST_FORM}", expected.path())]
    );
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

/// Publishes `address` as Linear's in this fixture's own database.
async fn publish(fixtures: &Fixtures, address: &str, retired: bool) {
    let database = fixtures.shared_lane().open(DbRole::Migrator, &[]).await;
    let mut connection = database.acquire().await.expect("a migrator connection");
    sqlx::query(
        "INSERT INTO connector.apps (provider, manifest, created_at, updated_at)
         VALUES ($1, $2, now(), now())
         ON CONFLICT (provider) DO UPDATE SET manifest = EXCLUDED.manifest, updated_at = now()",
    )
    .bind(LINEAR)
    .bind(json!({"token_url": address, "retired": retired}))
    .execute(&mut *connection)
    .await
    .expect("the app row must upsert");
}

#[tokio::test]
async fn an_edited_address_is_used_by_the_running_daemon() {
    // A database of its own, because every other suite reads the lane's rows.
    let fixtures = Fixtures::create_isolated().await;
    let vendor = Vendor::serving("auth.example.com").await;
    let plane = vendor.plane(&fixtures, LINEAR);
    let owner = bound(&fixtures).await;
    let handle = r#"{"integration":"linear","refresh_token":"rt-posted"}"#;
    seed_handle(&fixtures, &owner.workspace, LINEAR, handle).await;
    let now = fixtures.enrolled_at();

    let refused = mint(&plane, &owner, LINEAR, now)
        .await
        .expect_err("an app nobody published renews nothing");
    assert_eq!(refused.code(), error_code::CRED_BROKER_NOT_CONFIGURED);
    assert_eq!(vendor.posted(), Vec::<String>::new());

    publish(&fixtures, "https://auth.example.com/first", false).await;
    mint(&plane, &owner, LINEAR, now).await.expect("a renewal");
    // Retired as well as moved: people stay connected to a retired app.
    publish(&fixtures, "https://auth.example.com/second", true).await;
    mint(&plane, &owner, LINEAR, now)
        .await
        .expect("a cache hit");
    assert_eq!(vendor.posted().len(), 1, "a cached token was renewed");

    let expired = af_core::clock::after(now, Duration::from_hours(2));
    mint(&plane, &owner, LINEAR, expired)
        .await
        .expect("a renewal at the edited address");
    let second_form = FIRST_FORM.replace("rt-posted", "rt-replacement");
    assert_eq!(
        vendor.posted(),
        [
            format!("/first {FIRST_FORM}"),
            format!("/second {second_form}")
        ]
    );
    fixtures.cleanup().await;
}
