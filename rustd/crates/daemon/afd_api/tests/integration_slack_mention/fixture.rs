//! A deployment with the Slack app installed in one workspace, and fleets that
//! workspace attached to a channel.
//!
//! Everything a mention reads on its way to the ledger is real here: the app
//! bag the wall verifies against, the install row the team resolves through,
//! the sealed grant the bot's identity is read from, and fleet rows with the
//! `mention` rows a run's `trigger_add` writes. The bus is unreachable;
//! a turn commits to Postgres and its notification may fail independently.
//!
//! Slack is a loopback. A routed mention reads its thread back before it is
//! admitted, and the connectors' exchange is pinned at [`FakeSlack`] so that
//! read — carrying the fixture grant's bearer — never leaves the machine.

use af_core::id::Uuid7;
use af_wire::trigger_verb::TriggerKind;
use afd_api_wire::access::namespace;
use afd_connector::Provider;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    AccessRestrictionSeed, FleetSeed, InstallSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id,
};
use afd_tenant::test_util::{Signup, sign_up};
use afd_turns::Producer;
use afd_vault::{Kind, SecretBody, SecretName};

use super::{Subscribed, harness};
use afd_connector::test_util::FakeSlack;

/// The field a connector's app bag carries its inbound signing secret in.
const SIGNING_FIELD: &str = "signing_secret";

/// What this deployment's Slack app signs its deliveries with.
pub(super) const SIGNING_SECRET: &[u8] = b"fixture-slack-mention-signing-secret";

/// The bot's own user id, as the grant records it.
pub(super) const BOT_USER: &str = "UBOTFIXTURE";

/// What every fixture person's subject starts with.
const SUBJECT_PREFIX: &str = "user_live_slack_mention_";

/// One turn row, as the ledger holds it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Admitted {
    pub(super) fleet: Uuid7,
    pub(super) actor: String,
    pub(super) event_type: String,
    pub(super) request_json: String,
    pub(super) reply_provider: Option<String>,
    pub(super) reply_address: Option<String>,
}

/// A deployment with the Slack app installed for one team.
pub(super) struct Fixture {
    lane: TestDatabase,
    database: Db,
    subject: String,
    tenant: Uuid7,
    other_tenant: Uuid7,
    other_workspace: Uuid7,
    admin: Uuid7,
    pub(super) workspace: Uuid7,
    user: Uuid7,
    /// The Slack team this fixture's install maps, unique per fixture so two
    /// suites in one database never resolve each other's workspace.
    pub(super) team: String,
    /// Where the router reads a thread back.
    pub(super) slack: FakeSlack,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        Self::create_with(&[]).await
    }

    /// A fixture whose pool is opened with `extra` environment, such as a
    /// pool size a suite needs to prove what one request holds.
    pub(super) async fn create_with(extra: &[(&str, &str)]) -> Self {
        let lane = TestDatabase::shared();
        let tenant = mint_id();
        Self {
            database: lane.open(DbRole::Api, extra).await,
            slack: FakeSlack::start().await,
            subject: format!("{SUBJECT_PREFIX}{}", mint_id()),
            team: format!("T{}", tenant.as_str().replace('-', "").to_ascii_uppercase()),
            tenant,
            other_tenant: mint_id(),
            other_workspace: mint_id(),
            admin: mint_id(),
            workspace: mint_id(),
            user: mint_id(),
            lane,
        }
    }

    /// The pool this fixture's rows live in.
    pub(super) fn database(&self) -> Db {
        self.database.clone()
    }

    /// The organization (`tenant_id`) the team resolves to.
    pub(super) const fn tenant(&self) -> &Uuid7 {
        &self.tenant
    }

    /// The workspace the team resolves to.
    pub(super) const fn workspace(&self) -> &Uuid7 {
        &self.workspace
    }

    /// The production router over this deployment's live stores, its vendor
    /// calls pinned at the loopback Slack.
    pub(super) fn router(&self) -> axum::Router {
        self.instance().router()
    }

    /// The production ingress over this fixture's database, for a case that
    /// drives one of its statements directly rather than through a delivery.
    /// Its vault key and bus are never reached by the statements it runs.
    pub(super) fn ingress(&self) -> afd_ingress::Ingress {
        harness::unreachable_ingress(self.database.clone())
    }

    fn instance(&self) -> harness::Fleet {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_platform_admin(self.admin.clone())
        .with_live_connectors(
            self.database.clone(),
            afd_bus::test_util::unreachable(),
            self.slack.base().to_owned(),
        )
    }

    /// The tenant, both workspaces, the person, the app bag, the install row
    /// and the workspace's sealed grant.
    pub(super) async fn seed(&self) {
        sign_up(
            &self.database,
            &Signup {
                tenant: &self.tenant,
                user: &self.user,
                subject: &self.subject,
                email: "mention-live@example.test",
                name: "slack-team",
                display_name: None,
                workspace: &self.workspace,
            },
        )
        .await;
        let mut connection = self.database.acquire().await.expect("an API connection");
        WorkspaceSeed::new(&self.admin, &self.tenant)
            .name("platform-admin")
            .insert(&mut *connection)
            .await
            .expect("the admin workspace seeds");
        let metadata = serde_json::json!({"bot_user_id": BOT_USER}).to_string();
        InstallSeed::new(Provider::Slack.id(), &self.team, &self.tenant)
            .metadata_json(&metadata)
            .insert(&mut *connection)
            .await
            .expect("the install seeds");
        drop(connection);

        let secret = str::from_utf8(SIGNING_SECRET).expect("the fixture secret is text");
        self.seal(
            &self.admin,
            &Provider::Slack.app_key(),
            Kind::PlatformKey,
            &format!(r#"{{"client_id":"fixture","{SIGNING_FIELD}":"{secret}"}}"#),
        )
        .await;
        let raw =
            serde_json::value::RawValue::from_string(r#"{"bot_token":"xoxb-fixture"}"#.to_owned())
                .expect("json");
        let sealed = harness::vault(self.database.clone())
            .tenant_upsert(
                &self.tenant,
                Provider::Slack.grant_key(),
                &SecretBody::parse(&raw, Kind::Connection).expect("connection body"),
                afd_db::test_util::SEEDED_AT,
            )
            .await;
        assert!(sealed.is_ok(), "the fixture Slack grant seals: {sealed:?}");
    }

    /// A fleet in the team's workspace, stored from the native `config` a
    /// reviewed setup would store, with `status`.
    pub(super) async fn fleet(&self, config: &Subscribed, status: &str) -> Uuid7 {
        self.fleet_in(&self.workspace, config, status, None).await
    }

    /// The same fleet, saved under `saved` rather than its definition's name,
    /// as a person who renamed it on save leaves it.
    pub(super) async fn fleet_saved_as(
        &self,
        config: &Subscribed,
        status: &str,
        saved: &str,
    ) -> Uuid7 {
        self.fleet_in(&self.workspace, config, status, Some(saved))
            .await
    }

    /// A fleet in another organization: the one a Slack team that moved has
    /// left behind.
    pub(super) async fn fleet_elsewhere(&self, config: &Subscribed, status: &str) -> Uuid7 {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.other_tenant)
            .name("other-org")
            .insert(&mut *connection)
            .await
            .expect("the other organization seeds");
        WorkspaceSeed::new(&self.other_workspace, &self.other_tenant)
            .name("other-workspace")
            .insert(&mut *connection)
            .await
            .expect("the other workspace seeds");
        drop(connection);
        self.fleet_in_tenant(
            &self.other_tenant,
            &self.other_workspace,
            config,
            status,
            None,
        )
        .await
    }

    /// A fleet in the workspace with no channel mention trigger pinned.
    pub(super) async fn fleet_unpinned(&self, name: &str, status: &str) -> Uuid7 {
        let fleet = mint_id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        FleetSeed::new(&fleet, &self.workspace, &self.tenant, status)
            .name(name)
            .at(afd_db::test_util::SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("the unpinned fleet row seeds");
        fleet
    }

    /// Blocks `slack` access on `fleet` via `fleet.access_restrictions`.
    pub(super) async fn restrict_slack(&self, fleet: &Uuid7) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        AccessRestrictionSeed::new(fleet, namespace::VAULT, Provider::Slack.grant_key())
            .at(afd_db::test_util::SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("the slack restriction seeds");
    }

    async fn fleet_in(
        &self,
        workspace: &Uuid7,
        config: &Subscribed,
        status: &str,
        saved: Option<&str>,
    ) -> Uuid7 {
        self.fleet_in_tenant(&self.tenant, workspace, config, status, saved)
            .await
    }

    async fn fleet_in_tenant(
        &self,
        tenant: &Uuid7,
        workspace: &Uuid7,
        config: &Subscribed,
        status: &str,
        saved: Option<&str>,
    ) -> Uuid7 {
        let fleet = mint_id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        FleetSeed::new(&fleet, workspace, tenant, status)
            .name(saved.unwrap_or(&config.name))
            .at(afd_db::test_util::SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("the fleet row seeds");
        drop(connection);
        harness::triggers::seed(
            &self.database,
            &fleet,
            workspace,
            harness::triggers::Seeded {
                channel: Some(&config.channel),
                ..harness::triggers::Seeded::new(TriggerKind::Mention, Provider::Slack.id())
            },
        )
        .await;
        fleet
    }

    /// The turn a mention key produced, if any.
    pub(super) async fn turn(&self, key: &str) -> Option<Admitted> {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query_as::<
            _,
            (
                Uuid7,
                String,
                String,
                String,
                Option<String>,
                Option<String>,
            ),
        >(
            "SELECT fleet_id, actor, kind, request_json::text, reply_provider, \
                    reply_address \
             FROM loops.active_turns WHERE producer = $1 AND producer_key = $2 \
             UNION ALL \
             SELECT fleet_id, actor, kind, request_json::text, reply_provider, \
                    reply_address \
             FROM loops.done_turns WHERE producer = $1 AND producer_key = $2",
        )
        .bind(Producer::SlackMention.as_str())
        .bind(key)
        .fetch_optional(&mut *connection)
        .await
        .expect("the turn reads")
        .map(
            |(fleet, actor, event_type, request_json, reply_provider, reply_address)| Admitted {
                fleet,
                actor,
                event_type,
                request_json,
                reply_provider,
                reply_address,
            },
        )
    }

    /// How many mention turns this fixture's team produced.
    pub(super) async fn turns(&self) -> i64 {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM loops.active_turns \
                     WHERE producer = $1 AND producer_key LIKE $2 || ':%') \
                  + (SELECT COUNT(*) FROM loops.done_turns \
                     WHERE producer = $1 AND producer_key LIKE $2 || ':%')",
        )
        .bind(Producer::SlackMention.as_str())
        .bind(&self.team)
        .fetch_one(&mut *connection)
        .await
        .expect("the turn count reads")
    }

    async fn seal(&self, workspace: &Uuid7, key: &str, kind: Kind, document: &str) {
        let raw = serde_json::value::RawValue::from_string(document.to_owned())
            .expect("the fixture bag is an object");
        let sealed = harness::vault(self.database.clone())
            .create(
                workspace,
                &SecretName::parse(key).expect("the vault key is a storable name"),
                &SecretBody::parse(&raw, kind).expect("the fixture bag is a storable body"),
                afd_db::test_util::SEEDED_AT,
            )
            .await;
        assert!(sealed.is_ok(), "the fixture bag {key} seals: {sealed:?}");
    }

    pub(super) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        let mut transaction = sqlx::Acquire::begin(&mut *connection)
            .await
            .expect("the cleanup transaction opens");
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = ANY($1)")
            .bind(vec![&self.admin, &self.workspace])
            .execute(&mut *transaction)
            .await
            .expect("the sealed bags clean up");
        sqlx::query("DELETE FROM identity.tenants WHERE id = ANY($1)")
            .bind(vec![&self.tenant, &self.other_tenant])
            .execute(&mut *transaction)
            .await
            .expect("the scoped fixture cleans up");
        transaction
            .commit()
            .await
            .expect("the scoped cleanup commits");
        drop(connection);
        drop(self.database);
        self.lane.cleanup().await;
    }
}
