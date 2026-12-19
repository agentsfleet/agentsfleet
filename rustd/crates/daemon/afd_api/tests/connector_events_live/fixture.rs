//! A deployment holding a connector app, and the vault the wall reads it from.
//!
//! `connector_events_route.rs` proves the two refusals that happen before the
//! vault. Everything past them needs one, because
//! `verified_connector_events` reads the `<provider>-app` bag's
//! `signing_secret` out of the platform admin workspace — so a suite about what
//! a VERIFIED delivery earns cannot exist without a sealed bag.
//!
//! # The bag with no signing secret is its own fixture, not an absence
//!
//! A deployment that connected a provider but never configured its inbound
//! signing secret holds a bag that opens and lacks one field. That is a
//! different state from holding no bag at all, and the daemon answers both
//! `UZ-WH-020` deliberately — which is exactly why a test has to be able to
//! build the first one.

use af_core::id::Uuid7;
use afd_connector::Provider;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use afd_vault::{Kind, SecretBody, SecretName};

use super::harness;

/// The field a connector's app bag carries its inbound signing secret in.
///
/// `afd_connector`'s `FIELD_SIGNING_SECRET`, which is private to the reader. A
/// fixture spelling it differently would seal a bag that opens and answers no
/// secret, which the wall reads as unconfigured — passing the refusal tests for
/// the wrong reason and failing the acceptance one with no clue why.
const SIGNING_FIELD: &str = "signing_secret";

/// What this deployment's connector app signs its deliveries with.
pub(super) const SIGNING_SECRET: &[u8] = b"fixture-connector-app-signing-secret";

/// A secret that is not [`SIGNING_SECRET`], for the wrong-key half.
pub(super) const WRONG_SECRET: &[u8] = b"fixture-connector-app-other-secret";

/// What every fixture person's subject starts with — see the callback fixture.
const SUBJECT_PREFIX: &str = "user_live_connector_events_";

/// Whether this deployment configured an inbound signing secret.
#[derive(Debug, Clone, Copy)]
pub(super) enum Configured {
    /// A bag carrying [`SIGNING_SECRET`], which is the ordinary state.
    Signing,
    /// A bag that opens and carries no signing secret at all.
    WithoutSecret,
}

/// A deployment with a platform admin workspace holding a connector app.
pub(super) struct Fixture {
    lane: TestDatabase,
    database: Db,
    subject: String,
    tenant: Uuid7,
    admin: Uuid7,
    user: Uuid7,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        let lane = TestDatabase::shared();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            subject: format!("{SUBJECT_PREFIX}{}", mint_id()),
            tenant: mint_id(),
            admin: mint_id(),
            user: mint_id(),
            lane,
        }
    }

    /// The production router over this deployment's live vault.
    ///
    /// The queue stays unreachable, and that is a property of the surface
    /// rather than an omission: this route verifies and answers, and a delivery
    /// it acted on would be the event producer the milestone does not build.
    pub(super) fn router(&self) -> axum::Router {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_platform_admin(self.admin.clone())
        .router()
    }

    pub(super) async fn seed(&self, configured: Configured) {
        self.seed_rows().await;
        let bag = match configured {
            Configured::Signing => {
                let secret = str::from_utf8(SIGNING_SECRET).expect("the fixture secret is text");
                format!(r#"{{"client_id":"fixture","{SIGNING_FIELD}":"{secret}"}}"#)
            }
            Configured::WithoutSecret => r#"{"client_id":"fixture"}"#.to_owned(),
        };
        self.seal(&Provider::Slack.app_key(), &bag).await;
    }

    /// The tenant, its platform admin workspace, and the person who owns it.
    async fn seed_rows(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Connector events live")
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&self.admin, &self.tenant)
            .name("platform-admin")
            .insert(&mut *connection)
            .await
            .expect("its workspace seeds");
        UserSeed::new(
            &self.user,
            &self.tenant,
            &self.subject,
            "events-live@example.test",
        )
        .insert(&mut *connection)
        .await
        .expect("its person seeds");
    }

    /// Seals `document` into the admin workspace under `key`.
    ///
    /// Through the real vault under the harness's own key: a row this fixture
    /// hand-wrote would be one the wall could not open, and the wall answers
    /// `UZ-WH-020` for that — indistinguishable from having stored nothing.
    async fn seal(&self, key: &str, document: &str) {
        let raw = serde_json::value::RawValue::from_string(document.to_owned())
            .expect("the fixture bag is an object");
        let sealed = harness::vault(self.database.clone())
            .create(
                &self.admin,
                &SecretName::parse(key).expect("the vault key is a storable name"),
                &SecretBody::parse(&raw, Kind::PlatformKey)
                    .expect("the fixture bag is a storable body"),
                afd_db::test_util::SEEDED_AT,
            )
            .await;
        assert!(sealed.is_ok(), "the fixture bag {key} seals: {sealed:?}");
    }

    /// How many rows this deployment's fleets have accumulated.
    ///
    /// The negative that makes "acknowledged and dropped" mean something: an
    /// acknowledgement is only correct while nothing acted on the delivery, and
    /// a status code cannot show that.
    pub(super) async fn fleet_turns(&self) -> i64 {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM loops.active_turns e \
                     JOIN fleet.fleets f ON f.id = e.fleet_id \
                     WHERE f.tenant_id = $1 AND e.opened_at IS NOT NULL) \
                  + (SELECT COUNT(*) FROM loops.done_turns e \
                     JOIN fleet.fleets f ON f.id = e.fleet_id \
                     WHERE f.tenant_id = $1 AND e.opened_at IS NOT NULL)",
        )
        .bind(&self.tenant)
        .fetch_one(&mut *connection)
        .await
        .expect("the fleet event count reads")
    }

    pub(super) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        let mut transaction = sqlx::Acquire::begin(&mut *connection)
            .await
            .expect("the cleanup transaction opens");
        sqlx::query("DELETE FROM vault.secrets WHERE workspace_id = $1")
            .bind(self.admin)
            .execute(&mut *transaction)
            .await
            .expect("the sealed app bag cleans up");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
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
