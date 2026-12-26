//! An App installed on an account, and the workspace its deliveries route to.
//!
//! The App surface is the one that cannot be addressed: a provider App posts
//! every event for every repository it can see to ONE endpoint, carrying no
//! fleet, no workspace and no principal. Everything about where a delivery goes
//! is looked up — `connector.installs` maps the installation to a workspace,
//! and each fleet's `app_event` row in `fleet.triggers` decides which fleets
//! in it subscribed. No grant is read: receiving an event needs none.
//!
//! That lookup is `afd_ingress::app`, and it read almost no covered lines,
//! because every suite in front of it injects a stub that answers the routing
//! question from a script. A stub cannot get this wrong; a join can.
//!
//! # Two workspaces, because the surface has two
//!
//! The App's signing secret belongs to the DEPLOYMENT and is read from the
//! platform admin workspace — there is no binding yet when the signature is
//! checked, and there cannot be, since the delivery has to prove itself before
//! it can be routed. The fleets it wakes belong to a TENANT's workspace. One
//! workspace serving both would let a fixture pass while the daemon read the
//! wrong one.

use af_core::id::Uuid7;
use af_wire::trigger_verb::TriggerKind;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, InstallSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_tenant::test_util::{Signup, sign_up};
use afd_vault::{Kind, SecretBody, SecretName};

use super::harness;

/// The field a stored credential carries its shared secret in.
const WEBHOOK_SECRET_FIELD: &str = "webhook_secret";

/// The vault key the App's own signing secret is held under.
const APP_IDENTITY: &str = "app-github";

/// What the App signs its deliveries with.
pub(super) const APP_SECRET: &[u8] = b"fixture-github-app-signing-secret";

/// A secret that is not [`APP_SECRET`].
pub(super) const WRONG_SECRET: &[u8] = b"fixture-github-app-other-secret";

/// The installation the CAPTURED payload names.
///
/// Substituted per fixture by [`Fixture::delivery`], never used as-is:
/// `connector.installs` is unique on `(provider, external_account_id)`
/// DEPLOYMENT-wide, so a fixture mapping the captured id would collide with its
/// own leftovers and — worse — let the unmapped case find a mapping some other
/// test wrote. The same trap `identity.users.oidc_subject` sets one table over.
const CAPTURED_INSTALLATION: &str = "48765123";

/// The repository the fixture delivery names, from the captured payload.
pub(super) const REPOSITORY: &str = "example/platform";

/// A repository the fixture fleet did not subscribe to.
pub(super) const OTHER_REPOSITORY: &str = "example/unsubscribed";

/// The provider this App belongs to.
const PROVIDER: &str = "github";

/// What every fixture person's subject starts with.
const SUBJECT_PREFIX: &str = "user_live_app_ingress_";

/// Whether this deployment maps the delivery's installation to a workspace.
#[derive(Debug, Clone, Copy)]
pub(super) enum Mapped {
    /// The ordinary state: the installation routes to the tenant workspace.
    ToWorkspace,
    /// An App installed on an account that never finished connecting.
    Nowhere,
    /// The installation routes to another workspace, which holds no fleet
    /// subscribed to it.
    ToOtherWorkspace,
}

/// A deployment holding an App, and a tenant whose fleet subscribed to it.
pub(super) struct Fixture {
    lane: TestDatabase,
    pub(super) database: Db,
    bus: afd_bus::Handle,
    subject: String,
    tenant: Uuid7,
    other_tenant: Uuid7,
    /// Where the App's own signing secret lives.
    admin: Uuid7,
    /// Where the fleets an installation wakes live.
    pub(super) workspace: Uuid7,
    user: Uuid7,
    /// The fleet subscribed to [`REPOSITORY`].
    pub(super) fleet: Uuid7,
    /// This fixture's own installation identifier — see [`CAPTURED_INSTALLATION`].
    installation: String,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        let lane = TestDatabase::shared();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            bus: harness::bus().await,
            subject: format!("{SUBJECT_PREFIX}{}", mint_id()),
            tenant: mint_id(),
            other_tenant: mint_id(),
            admin: mint_id(),
            workspace: mint_id(),
            user: mint_id(),
            fleet: mint_id(),
            installation: minted_installation(),
            lane,
        }
    }

    /// The production router over both live stores and this deployment's App.
    pub(super) fn router(&self) -> axum::Router {
        harness::Fleet::live(
            self.database.clone(),
            &self.subject,
            afd_auth::scope::ScopeSet::from_scopes(&afd_auth::scope::Scope::ALL),
        )
        .with_live_ingress(self.database.clone(), self.bus.clone())
        .with_platform_admin(self.admin.clone())
        .router()
    }

    /// Seeds the deployment, the tenant, its fleet, and the install mapping.
    pub(super) async fn seed(&self, mapped: Mapped) {
        self.seed_rows().await;
        match mapped {
            Mapped::ToWorkspace => self.map_installation(&self.tenant).await,
            Mapped::ToOtherWorkspace => self.map_installation(&self.other_tenant).await,
            Mapped::Nowhere => {}
        }
        let text = str::from_utf8(APP_SECRET).expect("the fixture secret is text");
        self.seal(
            APP_IDENTITY,
            &format!(r#"{{"{WEBHOOK_SECRET_FIELD}":"{text}"}}"#),
        )
        .await;
    }

    /// The tenant, both workspaces, the person, the fleet and its App
    /// subscription row.
    ///
    /// The row is what `SELECT_APP_SUBSCRIBERS` reads: a fleet with no
    /// `app_event` row in the install's workspace is not a subscriber, and the
    /// row's repository list is the narrowing. The fleet holds no grant.
    async fn seed_rows(&self) {
        let email = format!("{}@example.test", self.subject);
        sign_up(
            &self.database,
            &Signup {
                tenant: &self.tenant,
                user: &self.user,
                subject: &self.subject,
                email: &email,
                name: "app-ingress",
                display_name: None,
                workspace: &self.workspace,
            },
        )
        .await;
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.other_tenant)
            .name("app-ingress-other")
            .insert(&mut *connection)
            .await
            .expect("the other tenant seeds");
        WorkspaceSeed::new(&self.admin, &self.tenant)
            .name("platform-admin")
            .insert(&mut *connection)
            .await
            .expect("the admin workspace seeds");
        FleetSeed::new(
            &self.fleet,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("app-ingress-fleet")
        .insert(&mut *connection)
        .await
        .expect("the fleet seeds");
        drop(connection);
        let repositories = [REPOSITORY.to_owned()];
        let events = ["workflow_run".to_owned()];
        harness::triggers::seed(
            &self.database,
            &self.fleet,
            &self.workspace,
            harness::triggers::Seeded {
                repositories: Some(&repositories),
                events: Some(&events),
                ..harness::triggers::Seeded::new(TriggerKind::AppEvent, PROVIDER)
            },
        )
        .await;
    }

    /// Maps the delivery's installation to `tenant`.
    async fn map_installation(&self, tenant: &Uuid7) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        InstallSeed::new(PROVIDER, &self.installation, tenant)
            .insert(&mut *connection)
            .await
            .expect("the installation maps to a tenant");
    }

    /// The captured delivery, addressed to THIS fixture's installation.
    pub(super) fn delivery(&self, body: &str) -> String {
        body.replace(CAPTURED_INSTALLATION, &self.installation)
    }

    /// What this fixture's installation is called, for the leak assertion.
    pub(super) fn installation(&self) -> &str {
        &self.installation
    }

    /// Seals `body` into the ADMIN workspace under `key`.
    async fn seal(&self, key: &str, body: &str) {
        let raw = serde_json::value::RawValue::from_string(body.to_owned())
            .expect("the fixture credential is an object");
        let sealed = harness::vault(self.database.clone())
            .create(
                &self.admin,
                &SecretName::parse(key).expect("the vault key is a storable name"),
                &SecretBody::parse(&raw, Kind::PlatformKey)
                    .expect("the fixture credential is a storable body"),
                afd_db::test_util::SEEDED_AT,
            )
            .await;
        assert!(sealed.is_ok(), "the fixture App secret seals: {sealed:?}");
    }

    /// How many events this deployment's fleets have accumulated.
    ///
    /// The negative that makes a drop mean something: a status code cannot show
    /// that nothing was acted on.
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

    /// Who each of the fixture fleet's turns was admitted from, oldest first.
    pub(super) async fn turn_actors(&self) -> Vec<String> {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query_scalar(
            "SELECT actor FROM ( \
                 SELECT actor, created_at, id FROM loops.active_turns WHERE fleet_id = $1 \
                 UNION ALL \
                 SELECT actor, created_at, id FROM loops.done_turns WHERE fleet_id = $1 \
             ) t ORDER BY created_at, id",
        )
        .bind(&self.fleet)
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
            .bind(self.admin)
            .execute(&mut *transaction)
            .await
            .expect("the sealed App secret cleans up");
        sqlx::query("DELETE FROM identity.tenants WHERE id IN ($1, $2)")
            .bind(&self.tenant)
            .bind(&self.other_tenant)
            .execute(&mut *transaction)
            .await
            .expect("the tenants cascade away");
        transaction.commit().await.expect("the cleanup commits");
        drop(connection);
        drop(self.database);
        drop(self.lane);
    }
}

/// A unique installation identifier, as the provider's JSON carries one.
///
/// A decimal NUMBER, and the two constraints are both load-bearing. It must be
/// unique because `connector.installs` is unique on
/// `(provider, external_account_id)` deployment-wide; and it must not lead with
/// a zero, because it is substituted into `installation.id` — a JSON number,
/// which a leading zero makes unparseable, and the route then answers
/// `UZ-WH-002` for a payload that looks fine to a reader.
///
/// Built from a `UUIDv7`'s RANDOM half rather than its whole: the leading digits
/// of a v7 are a timestamp, so two minted a millisecond apart share them.
fn minted_installation() -> String {
    let minted = mint_id().as_str().replace('-', "");
    let random_half = minted.get(20..).unwrap_or("1");
    let value = u64::from_str_radix(random_half, 16).unwrap_or(1);
    format!("{}", value.max(1))
}
