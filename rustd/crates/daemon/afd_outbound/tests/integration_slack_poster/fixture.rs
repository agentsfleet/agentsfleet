//! A workspace whose fleet asked a question, and the grant that answers it.
//!
//! Split from the Slack poster cases at the file cap, beside the fake Slack
//! they post to.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_connector::{Grants, Provider};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_outbound::Outgoing;
use afd_vault::{Kind, SecretBody, SecretName, Vault};

use super::{ANSWER, BOT_USER, CHANNEL, THREAD};

/// The key every fixture seals under — the harness's own, not a deployment's.
const FIXTURE_KEK: [u8; 32] = [7u8; 32];

/// Not [`FIXTURE_KEK`]: a vault holding it cannot open the fixture's grants.
const ANOTHER_KEK: [u8; 32] = [9u8; 32];

/// The status the seeded fleet carries.
const FLEET_ACTIVE: &str = "active";

/// A workspace whose fleet asked a question, and the grant that answers it.
pub(super) struct Fixture {
    lane: TestDatabase,
    database: Db,
    tenant: Uuid7,
    workspace: Uuid7,
    subject: String,
    user: Uuid7,
    fleet: Uuid7,
    event: Uuid7,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        let lane = TestDatabase::shared();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            workspace: mint_id(),
            subject: format!("user_live_slack_poster_{}", mint_id()),
            user: mint_id(),
            fleet: mint_id(),
            event: mint_id(),
            lane,
        }
    }

    pub(super) fn database(&self) -> Db {
        self.database.clone()
    }

    pub(super) async fn restrict_slack(&self) {
        let mut conn = self.database.acquire().await.expect("conn");
        afd_db::test_util::AccessRestrictionSeed::new(&self.fleet, "vault", "slack")
            .at(af_core::clock::now())
            .insert(&mut *conn)
            .await
            .expect("insert slack restriction");
    }

    fn vault(&self) -> Vault {
        Vault::new(
            self.database.clone(),
            Arc::new(Kek::from_bytes(FIXTURE_KEK)),
            Entropy::new(),
        )
    }

    pub(super) fn grants(&self) -> Grants {
        Grants::new(self.vault(), self.database.clone(), Entropy::new())
    }

    pub(super) const fn workspace(&self) -> &Uuid7 {
        &self.workspace
    }

    pub(super) const fn fleet(&self) -> &Uuid7 {
        &self.fleet
    }

    pub(super) const fn event(&self) -> &Uuid7 {
        &self.event
    }

    pub(super) async fn seal_provider_grant(&self, provider: Provider, body: String) {
        let raw = serde_json::value::RawValue::from_string(body)
            .expect("the fixture handle is an object");
        let sealed = self
            .vault()
            .create(
                &self.workspace,
                &SecretName::parse(provider.grant_key()).expect("a provider key is storable"),
                &SecretBody::parse(&raw, Kind::Connection)
                    .expect("the fixture handle is a storable body"),
                jiff::Timestamp::now(),
            )
            .await;
        assert!(sealed.is_ok(), "the fixture grant seals: {sealed:?}");
    }

    pub(super) fn poster(&self, api_base: &str) -> afd_outbound::SlackPoster {
        self.poster_under(FIXTURE_KEK, api_base)
    }

    /// A poster whose vault holds a different key than the one the grant was
    /// sealed under, as after a key change: every grant read fails to open.
    pub(super) fn poster_under_another_key(&self, api_base: &str) -> afd_outbound::SlackPoster {
        self.poster_under(ANOTHER_KEK, api_base)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a fixture client aimed at the suite's loopback Slack fake; afd_identity::direct would add a deadline and drop the environment proxy, neither of which this suite proves"
    )]
    fn poster_under(&self, kek: [u8; 32], api_base: &str) -> afd_outbound::SlackPoster {
        let vault = Vault::new(
            self.database.clone(),
            Arc::new(Kek::from_bytes(kek)),
            Entropy::new(),
        );
        afd_outbound::SlackPoster::new(
            Grants::new(vault, self.database.clone(), Entropy::new()),
            reqwest::Client::new(),
            api_base.to_owned(),
        )
    }

    /// The job the queue would have handed the worker.
    pub(super) fn job(&self) -> Outgoing {
        Outgoing {
            provider: Provider::Slack.id().to_owned(),
            destination: format!(r#"{{"channel_id":"{CHANNEL}","thread_ts":"{THREAD}"}}"#),
            workspace_id: self.workspace.clone(),
            fleet_id: self.fleet.clone(),
            turn_id: self.event.clone(),
            answer: ANSWER.to_owned(),
        }
    }

    /// Seeds the tenant, workspace and fleet whose grant the poster opens.
    ///
    /// No event row: where the answer belongs rides the job, and a poster that
    /// still read the turn's row would find nothing here and fail.
    pub(super) async fn seed(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Slack poster live")
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name("slack-poster")
            .insert(&mut *connection)
            .await
            .expect("the workspace seeds");
        sqlx::query(
            "WITH person AS ( \
               INSERT INTO identity.users \
                 (id, home_tenant_id, oidc_subject, email, created_at) \
               VALUES ($1, $2, $3, 'slack-poster@example.test', now()) \
             ) \
             INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at) \
             VALUES ($4, $2, $1, 'owner', now())",
        )
        .bind(&self.user)
        .bind(&self.tenant)
        .bind(&self.subject)
        .bind(mint_id())
        .execute(&mut *connection)
        .await
        .expect("the person seeds");
        FleetSeed::new(&self.fleet, &self.workspace, &self.tenant, FLEET_ACTIVE)
            .name("slack-poster-fleet")
            .insert(&mut *connection)
            .await
            .expect("the fleet seeds");
    }

    /// Seals a Slack grant carrying `token` and the bot user it posts as.
    pub(super) async fn seal_grant(&self, token: &str) {
        self.insert_slack_install(serde_json::json!({"bot_user_id": BOT_USER}))
            .await;
        self.seal(format!(r#"{{"bot_token":"{token}"}}"#)).await;
    }

    /// Seals a Slack grant carrying `token` and no bot user, as a grant
    /// written before the connect recorded one is.
    pub(super) async fn seal_grant_naming_no_bot_user(&self, token: &str) {
        self.insert_slack_install(serde_json::json!({})).await;
        self.seal(format!(r#"{{"bot_token":"{token}"}}"#)).await;
    }

    async fn insert_slack_install(&self, metadata: serde_json::Value) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(
            "INSERT INTO connector.installs \
               (id, provider, external_account_id, workspace_id, metadata, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, now(), now()) \
             ON CONFLICT (provider, external_account_id) DO UPDATE \
                SET workspace_id = EXCLUDED.workspace_id, \
                    metadata = EXCLUDED.metadata, \
                    updated_at = now()",
        )
        .bind(mint_id())
        .bind(Provider::Slack.id())
        .bind(format!("T-{}", self.workspace))
        .bind(&self.workspace)
        .bind(metadata)
        .execute(&mut *connection)
        .await
        .expect("the Slack install row seeds");
    }

    async fn seal(&self, body: String) {
        let raw = serde_json::value::RawValue::from_string(body)
            .expect("the fixture handle is an object");
        let sealed = self
            .vault()
            .create(
                &self.workspace,
                &SecretName::parse(Provider::Slack.grant_key())
                    .expect("a provider key is storable"),
                &SecretBody::parse(&raw, Kind::Connection)
                    .expect("the fixture handle is a storable body"),
                jiff::Timestamp::now(),
            )
            .await;
        assert!(sealed.is_ok(), "the fixture grant seals: {sealed:?}");
    }

    pub(super) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        let mut transaction = sqlx::Acquire::begin(&mut *connection)
            .await
            .expect("the cleanup transaction opens");
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1")
            .bind(&self.workspace)
            .execute(&mut *transaction)
            .await
            .expect("the sealed grant cleans up");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *transaction)
            .await
            .expect("the tenant cascades away");
        transaction.commit().await.expect("the cleanup commits");
        drop(connection);
        drop(self.database);
        drop(self.lane);
    }
}
