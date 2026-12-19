//! A fleet that takes signed deliveries, and the live stores it resolves through.
//!
//! Every other signed-ingress suite runs on `Scripted`, which answers the three
//! questions from a script a test wrote. That proves what the HANDLER decides
//! and deliberately proves nothing about the store underneath it — which is why
//! `afd_http`'s production `impl WebhookIngress for Ingress` and the whole of
//! `afd_ingress`'s app resolution read zero covered lines: nothing runs them.
//!
//! This fixture is the other half. The router is the production one over a live
//! Postgres and the lane's NATS, so a delivery here resolves its binding out
//! of `fleet.fleets`, opens its secret out of `vault.secrets`, and lands its
//! claim in the turns ledger exactly as the daemon does it.

use af_core::id::Uuid7;
use af_wire::trigger_verb::TriggerKind;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TestDatabase, mint_id};
use afd_tenant::test_util::{Signup, sign_up};
use afd_vault::{Kind, SecretBody, SecretName};

use super::harness;

/// The field a stored credential carries its shared secret in.
///
/// `afd_ingress`'s `WEBHOOK_SECRET_FIELD`, which is private to that reader.
/// Spelling it differently here would seal a credential that opens and answers
/// no secret — which the wall reads as unconfigured, passing a refusal test for
/// the wrong reason.
const WEBHOOK_SECRET_FIELD: &str = "webhook_secret";

/// The vault key the fixture fleet's trigger names.
pub(super) const CREDENTIAL: &str = "ingress-live-credential";

/// What this fleet's provider signs its deliveries with.
pub(super) const SIGNING_SECRET: &[u8] = b"fixture-ingress-live-signing-secret";

/// A secret that is not [`SIGNING_SECRET`], for the wrong-key half.
pub(super) const WRONG_SECRET: &[u8] = b"fixture-ingress-live-other-secret";

/// The provider the fixture fleet's trigger declares.
pub(super) const SOURCE: &str = "github";

/// What every fixture person's subject starts with.
const SUBJECT_PREFIX: &str = "user_live_ingress_";

/// Whether the fixture fleet will take new work.
#[derive(Debug, Clone, Copy)]
pub(super) enum Runnable {
    /// The ordinary state: a delivery runs the fleet.
    Active,
    /// Archived — a delivery is acknowledged and dropped.
    Archived,
}

impl Runnable {
    /// The `fleet.fleets.status` value this state stores as.
    const fn stored(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }
}

/// Whether this workspace holds a usable secret for the fleet's trigger.
#[derive(Debug, Clone, Copy)]
pub(super) enum Secret {
    /// A credential carrying [`SIGNING_SECRET`].
    Stored,
    /// No credential at all, which is the unconfigured state.
    Absent,
}

/// A workspace holding one fleet that takes signed deliveries.
pub(super) struct Fixture {
    lane: TestDatabase,
    database: Db,
    bus: afd_bus::Handle,
    subject: String,
    tenant: Uuid7,
    pub(super) workspace: Uuid7,
    user: Uuid7,
    /// The fleet a delivery is addressed to.
    pub(super) fleet: Uuid7,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        let lane = TestDatabase::shared();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            bus: harness::bus().await,
            subject: format!("{SUBJECT_PREFIX}{}", mint_id()),
            tenant: mint_id(),
            workspace: mint_id(),
            user: mint_id(),
            fleet: mint_id(),
            lane,
        }
    }

    /// The production router, resolving through both live stores.
    pub(super) fn router(&self) -> axum::Router {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_live_ingress(self.database.clone(), self.bus.clone())
        .with_platform_admin(self.workspace.clone())
        .router()
    }

    /// Seeds the tenant, its workspace, the person, and one fleet.
    pub(super) async fn seed(&self, runnable: Runnable, secret: Secret) {
        self.seed_rows(runnable).await;
        if matches!(secret, Secret::Stored) {
            let text = str::from_utf8(SIGNING_SECRET).expect("the fixture secret is text");
            self.seal(
                CREDENTIAL,
                &format!(r#"{{"{WEBHOOK_SECRET_FIELD}":"{text}"}}"#),
            )
            .await;
            self.seal(
                "clerk",
                &serde_json::json!({"webhook_secret": harness::webhook::SVIX_SECRET}).to_string(),
            )
            .await;
        }
    }

    /// The tenant, its workspace, its person, the fleet a delivery names, and
    /// its webhook rows.
    ///
    /// A row for [`SOURCE`] naming [`CREDENTIAL`] is what makes a delivery
    /// resolve to a binding at all — a fleet with no webhook row for the
    /// URL's source is `Ok(None)` and answers `UZ-WH-001`, which is a
    /// different test.
    async fn seed_rows(&self, runnable: Runnable) {
        sign_up(
            &self.database,
            &Signup {
                tenant: &self.tenant,
                user: &self.user,
                subject: &self.subject,
                email: "ingress-live@example.test",
                name: "ingress-live",
                display_name: None,
                workspace: &self.workspace,
            },
        )
        .await;
        FleetSeed::new(
            &self.fleet,
            &self.workspace,
            &self.tenant,
            runnable.stored(),
        )
        .name("ingress-live-fleet")
        .insert(&mut *self.database.acquire().await.expect("an API connection"))
        .await
        .expect("the fleet seeds");
        for seeded in rows() {
            harness::triggers::seed(&self.database, &self.fleet, &self.workspace, seeded).await;
        }
    }

    /// Seals `body` into this workspace under `key`, through the real vault.
    ///
    /// A row hand-written here would be one the reader could not open, and the
    /// wall answers `UZ-WH-020` for that — indistinguishable from having stored
    /// nothing, so the acceptance test would pass for the wrong reason.
    pub(super) async fn seal(&self, key: &str, body: &str) {
        let raw = serde_json::value::RawValue::from_string(body.to_owned())
            .expect("the fixture credential is an object");
        let sealed = harness::vault(self.database.clone())
            .create(
                &self.workspace,
                &SecretName::parse(key).expect("the vault key is a storable name"),
                &SecretBody::parse(&raw, Kind::WebhookSecret)
                    .expect("the fixture credential is a storable body"),
                afd_db::test_util::SEEDED_AT,
            )
            .await;
        assert!(sealed.is_ok(), "the fixture credential seals: {sealed:?}");
    }

    /// The database a case writes its own rows through.
    pub(super) const fn database(&self) -> &Db {
        &self.database
    }

    /// Who each of the fixture fleet's turns was admitted from, oldest first.
    ///
    /// The history-only receipts storing a signing secret writes on a fleet
    /// whose trigger names it are not admitted work, so they are left out.
    pub(super) async fn turn_actors(&self) -> Vec<String> {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query_scalar(
            "SELECT actor FROM ( \
                 SELECT actor, created_at, id FROM loops.active_turns WHERE fleet_id = $1 AND kind <> $2 \
                 UNION ALL \
                 SELECT actor, created_at, id FROM loops.done_turns WHERE fleet_id = $1 AND kind <> $2 \
             ) t ORDER BY created_at, id",
        )
        .bind(&self.fleet)
        .bind(afd_turns::view::activity::EVENT_TYPE_ACTIVITY)
        .fetch_all(&mut *connection)
        .await
        .expect("the fleet's turns read")
    }

    pub(super) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        let mut transaction = sqlx::Acquire::begin(&mut *connection)
            .await
            .expect("the cleanup transaction opens");
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1")
            .bind(self.workspace)
            .execute(&mut *transaction)
            .await
            .expect("the sealed credential cleans up");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *transaction)
            .await
            .expect("the tenant cascades away");
        transaction.commit().await.expect("the cleanup commits");
        drop(connection);
        drop(self.lane);
    }
}

/// The second verifiable source the fleet's rows name.
pub(super) const SECOND_SOURCE: &str = "linear";

/// Registry and declared recipes sharing one stored fleet, as its rows. The
/// `github` row is one a run's `trigger_add` refuses; the per-fleet GitHub
/// route still reads a webhook row for its source.
fn rows() -> [harness::triggers::Seeded<'static>; 4] {
    use harness::triggers::Seeded;
    [
        Seeded {
            secret_name: Some(CREDENTIAL),
            ..Seeded::new(TriggerKind::Webhook, SOURCE)
        },
        Seeded {
            secret_name: Some(CREDENTIAL),
            ..Seeded::new(TriggerKind::Webhook, SECOND_SOURCE)
        },
        Seeded {
            verifier: Some(("svix-v1", None)),
            ..Seeded::new(TriggerKind::Webhook, "clerk")
        },
        Seeded {
            secret_name: Some(CREDENTIAL),
            verifier: Some(("body-hex-sha256", Some("x-acme-signature"))),
            ..Seeded::new(TriggerKind::Webhook, "acme")
        },
    ]
}
