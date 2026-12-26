//! One connect, start to landed grant, over a loopback vendor.
//!
//! # Why the whole round trip and not each step
//!
//! Every step here is proven alone somewhere: `state`'s suite signs and
//! verifies, `connect_verify` checks the starter, `integration_vendor_contract` asks the
//! real endpoints what they answer, and `integration_platform_app` reads the
//! app bag. What none of them reaches is the HANDOFF — a nonce minted by
//! `start` and consumed by `spend`, a code redeemed at the address
//! the app's row lists, and an answer parsed into the handle the vault then
//! seals under the provider's own key. Each of those is one function passing a
//! value to the next, and a value passed wrongly type-checks.
//!
//! Jira is the provider worth driving, because its completion is the only one
//! that makes a SECOND vendor call: the token answer alone does not say which
//! site the grant is scoped to, so `read_jira` resolves it and folds the cloud
//! id into the handle. A connect that skipped that lands a grant naming no
//! site, which fails later at the first API call rather than here.
//!
//! # The loopback vendor, and why pinning is what makes this safe
//!
//! `Exchange::pointed_at` moves every host one connect dials, so a single
//! listener answers both the token POST and the site listing, routed by path.
//! Nothing in this file can reach Atlassian: the pin is the whole reason a
//! round-trip test can redeem a code at all.
//!
//! Named `integration_*` so the unit lane compiles and lints this without
//! datastores; `make test-integration` is the only lane that runs it.
//!
//! Split at the file-length cap three ways, along the seams the round trip
//! already has: this half stands the deployment up, [`vendor`] answers as
//! Atlassian, and [`cases`] drives the verbs.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod accounts;
mod cases;
mod disconnect;
mod grant_handles;
mod handle_shapes;
mod hosted_mcp;
mod hosted_refresh;
mod listed;
mod person;
mod routing;
mod vendor;

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::entropy::Entropy;
use af_crypto::envelope::Sealer;
use af_crypto::secret::{Kek, SecretBytes, SecretString};
use afd_connector::app::PlatformApp;
use afd_connector::connect::{Connectors, Spent, Started, Starting};
use afd_connector::exchange::Exchange;
use afd_connector::grant::Grants;
use afd_connector::provider::Provider;
use afd_connector::{Finishing, Landed};
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_db::{Db, Migrator};
use afd_vault::{SecretName, Vault};
use jiff::Timestamp;

use self::vendor::FakeAtlassian;

/// The key every fixture in this lane seals and opens under.
const FIXTURE_KEK_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The instant the round trip is driven at: what the daemon's clock would read
/// for the state and the connect stamp. Every row's stamp is the database's.
const NOW: Timestamp = Timestamp::constant(1_700_000_000, 0);

/// The app an operator registered for this deployment, whichever vendor's it
/// is: each reader takes only the fields its kind of flow has.
const APP_BAG: &str = r#"{"client_id":"roundtrip-client","client_secret":"roundtrip-secret","token":"roundtrip-token","subscription_code":"roundtrip-code"}"#;

/// Who pressed Connect, as the identity provider names them.
const SUBJECT: &str = "user_roundtrip";

/// Where the provider sends the browser back.
const REDIRECT_URI: &str = "https://fixture.invalid/connect/jira/callback";

/// The deployment's API base URL used for webhook registrations.
const API_BASE_URL: &str = "https://api.fixture.invalid";

/// The authorization code the callback carried.
const CODE: &str = "a-fixture-authorization-code";

/// The key a person subscribed at a vendor comes back with.
const USER_KEY: &str = "a-fixture-user-key";

/// What this deployment signs install states with.
pub(crate) fn signing_secret() -> SecretBytes {
    SecretBytes::new(b"a-fixture-state-signing-secret".to_vec())
}

/// One live deployment: its admin workspace, the workspace being connected,
/// and the stores a connect acts through.
pub(crate) struct Round {
    pub(crate) connectors: Connectors,
    pub(crate) admin: Uuid7,
    pub(crate) workspace: Uuid7,
    /// The tenant both workspaces belong to.
    pub(crate) tenant: Uuid7,
    vault: Vault,
    database: Db,
    lane: TestDatabase,
}

impl Round {
    /// Seeds both workspaces and binds the connectors to `vendor`.
    pub(crate) async fn create(vendor: &FakeAtlassian) -> Self {
        Self::over(TestDatabase::shared(), vendor.base()).await
    }

    /// [`Round::create`] over a migrated database of its own, beside the
    /// migrator's handle to it: for a case that changes the schema, such as a
    /// trigger that fails a write on demand, which the shared lane must not see.
    /// End it with [`Round::drop_private`].
    pub(crate) async fn create_private(vendor: &FakeAtlassian) -> (Self, Db) {
        let (lane, migrator) = private_lane().await;
        (Self::over(lane, vendor.base()).await, migrator)
    }

    /// Seeds both workspaces in `lane` and binds the connectors to `vendor`.
    #[expect(
        clippy::disallowed_methods,
        reason = "the fake vendor listens on loopback; a test client needs neither a deadline nor a proxy rule"
    )]
    async fn over(lane: TestDatabase, origin: &str) -> Self {
        let client = reqwest::Client::new();
        let exchange = Exchange::new(client.clone()).pointed_at(origin.to_owned());
        Self::dialling(lane, client, exchange).await
    }

    /// [`Round::over`], reaching vendors through `client` and `exchange`.
    async fn dialling(lane: TestDatabase, client: reqwest::Client, exchange: Exchange) -> Self {
        af_core::test_util::trace::install_subscriber();
        let database = lane.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let admin = mint_id();
        let workspace = mint_id();
        seed_rows(&database, &tenant, &[&admin, &workspace]).await;

        let kek = Arc::new(Kek::from_hex(FIXTURE_KEK_HEX).expect("the fixture key is well formed"));
        let vault = Vault::new(database.clone(), Arc::clone(&kek), Entropy::new());
        let connectors = Connectors::new(
            PlatformApp::new(vault.clone()),
            Grants::new(vault.clone(), database.clone(), Entropy::new()),
            exchange,
            client,
            database.clone(),
            Entropy::new(),
        )
        .with_platform_admin(Some(admin.clone()));

        Self {
            connectors,
            admin,
            workspace,
            tenant,
            vault,
            database,
            lane,
        }
    }

    /// Seals the app bag this deployment connects `provider` with.
    pub(crate) async fn configure(&self, provider: Provider) {
        self.seal_into(&self.admin, &provider.app_key(), APP_BAG.as_bytes())
            .await;
    }

    /// Seals `body` under `name` in `workspace`, as the vault would store it.
    pub(crate) async fn seal_into(&self, workspace: &Uuid7, name: &str, body: &[u8]) {
        let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("the fixture key is well formed");
        let sealed = Sealer::new()
            .seal(&kek, &Aad::new(workspace.as_str(), name), body)
            .expect("the fixture body seals");
        let kind = if workspace == &self.admin {
            "platform_key"
        } else if name.ends_with("-webhook-secret") {
            "webhook_secret"
        } else {
            "connection"
        };
        insert_secret(&self.database, workspace, name, kind, &sealed).await;
    }

    /// Seals `body` under `name` in `tenant` (`vault.tenant_secrets`), bypassing JSON validation
    /// when a test intentionally seeds a malformed payload.
    pub(crate) async fn seal_tenant_raw(
        &self,
        tenant: &Uuid7,
        name: &str,
        meta_kind: &str,
        body: &[u8],
    ) {
        let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("the fixture key is well formed");
        let sealed = Sealer::new()
            .seal(
                &kek,
                &Aad::tenant_secret_current(tenant.as_str(), name),
                body,
            )
            .expect("the fixture body seals");
        let mut connection = self.database.acquire().await.expect("a pooled connection");
        sqlx::query(
            "INSERT INTO vault.tenant_secrets \
               (id, tenant_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
                secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), now()) \
             ON CONFLICT (tenant_id, key_name) DO UPDATE SET \
               dek_ciphertext = EXCLUDED.dek_ciphertext, \
               dek_nonce = EXCLUDED.dek_nonce, \
               dek_tag = EXCLUDED.dek_tag, \
               secret_nonce = EXCLUDED.secret_nonce, \
               secret_ciphertext = EXCLUDED.secret_ciphertext, \
               secret_tag = EXCLUDED.secret_tag, \
               kek_version = EXCLUDED.kek_version, \
               meta_kind = EXCLUDED.meta_kind, \
               updated_at = now()",
        )
        .bind(mint_id())
        .bind(tenant)
        .bind(name)
        .bind(sealed.wrapped_dek())
        .bind(sealed.dek_nonce().as_slice())
        .bind(sealed.dek_tag().as_slice())
        .bind(sealed.payload_nonce().as_slice())
        .bind(sealed.payload_ciphertext())
        .bind(sealed.payload_tag().as_slice())
        .bind(sealed.kek_version())
        .bind(meta_kind)
        .execute(&mut *connection)
        .await
        .expect("the sealed tenant row must insert");
    }

    /// Seals `body` under `name` in `tenant` (`vault.tenant_secrets`).
    pub(crate) async fn seal_tenant(&self, tenant: &Uuid7, name: &str, body: &[u8]) {
        let meta_kind = if name.ends_with("-webhook-secret") {
            "webhook_secret"
        } else {
            "connection"
        };
        self.seal_tenant_raw(tenant, name, meta_kind, body).await;
    }

    /// The grant store the connectors write through, for verbs a round trip
    /// does not drive: a direct land, and Disconnect.
    pub(crate) fn grants(&self) -> Grants {
        Grants::new(self.vault.clone(), self.database.clone(), Entropy::new())
    }

    /// The grant this connect landed, opened back out of the vault.
    pub(crate) async fn landed_grant(&self) -> serde_json::Value {
        let stored = self
            .vault
            .tenant_load_with_kind(&self.tenant, Provider::Jira.grant_key())
            .await
            .expect("the vault read runs")
            .expect("a completed connect sealed a grant");
        serde_json::from_slice(stored.bytes.expose()).expect("the handle is a JSON object")
    }

    /// Drops this fixture's rows; the tenant cascade takes workspaces and secrets.
    pub(crate) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("a pooled connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the fixture tenant must delete");
    }

    /// Drops the database [`Round::create_private`] made, and everything in it.
    pub(crate) async fn drop_private(self) {
        self.lane.cleanup().await;
    }
}

/// A migrated database of its own, with no published app in it.
async fn private_lane() -> (TestDatabase, Db) {
    let lane = TestDatabase::create().await;
    let migrator = lane.open(DbRole::Migrator, &[]).await;
    Migrator::new()
        .run(&migrator)
        .await
        .expect("the private database must migrate");
    (lane, migrator)
}

/// One tenant and its workspaces, which the vault's foreign key requires.
async fn seed_rows(database: &Db, tenant: &Uuid7, workspaces: &[&Uuid7]) {
    let mut connection = database.acquire().await.expect("a pooled connection");
    TenantSeed::new(tenant)
        .name("a connect fixture")
        .insert(&mut *connection)
        .await
        .expect("the tenant row must insert");
    for workspace in workspaces {
        WorkspaceSeed::new(workspace, tenant)
            .insert(&mut *connection)
            .await
            .expect("the workspace row must insert");
    }
}

/// Writes one sealed row the way an operator's save writes it.
async fn insert_secret(
    database: &Db,
    workspace: &Uuid7,
    name: &str,
    meta_kind: &str,
    sealed: &af_crypto::envelope::Envelope,
) {
    let mut connection = database.acquire().await.expect("a pooled connection");
    sqlx::query(
        "INSERT INTO vault.secrets \
           (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), now())",
    )
    .bind(mint_id())
    .bind(workspace)
    .bind(name)
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .bind(sealed.kek_version())
    .bind(meta_kind)
    .execute(&mut *connection)
    .await
    .expect("the sealed row must insert");
}

/// The `state` parameter the consent URL carries, itself or on the way back a
/// subscription names in it.
pub(crate) fn state_of(consent: &str) -> String {
    parameter(consent, "state")
        .or_else(|| parameter(&parameter(consent, "success")?, "state"))
        .expect("a consent URL carries its state")
}

/// One query parameter of `address`, decoded.
pub(crate) fn parameter(address: &str, name: &str) -> Option<String> {
    url::Url::parse(address)
        .expect("the address parses")
        .query_pairs()
        .find(|(key, _value)| key == name)
        .map(|(_key, value)| value.into_owned())
}
