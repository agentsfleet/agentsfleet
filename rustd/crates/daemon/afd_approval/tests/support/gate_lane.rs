//! The lane's database, its bus, and the rows a gate needs to exist.
//!
//! Built on [`afd_db::test_util::TestDatabase`], which hands back the database
//! the lane already migrated.
//!
//! # Its own fixture, and not `afd_fleet`'s
//!
//! The crate under test does not depend on the runner plane, so neither does
//! its suite. Seeding a tenant, a workspace and a fleet is three statements;
//! borrowing them from `afd_fleet::tests` would put runs, money and policy
//! behind a test about a person answering a question.
//!
//! # One tenant, and a workspace and fleet per test
//!
//! The tenant is shared scaffolding: every test writes the same row under
//! `ON CONFLICT (id) DO NOTHING`, whichever runs first wins, and nothing
//! asserts over it. The workspace and fleet are minted per test, because tests
//! DO assert over those — a count of a fleet's events, a listing of a
//! workspace's queue — and on one shared database a fixed pair puts every
//! sibling's rows inside this test's answer. That was a real failure, three
//! runs in a row on two different tests, and it is the line: shared when every
//! writer writes the same row, minted the moment a test reads a set.
//!
//! Shared lanes (`Lane::isolated`) need no teardown because
//! `TestDatabase::shared` owns no private database to drop. Tests asserting
//! over deployment-wide tables (such as cluster system timers) use
//! `Lane::private` and drop their database through `Lane::cleanup`.
//!
//! Each lane's connection to the integration lane's NATS carries activity
//! frames, and a test subscribes through the same handle the inbox publishes
//! on. Answer turns commit to the turn ledger; notification failure cannot
//! undo them.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
#![allow(
    dead_code,
    reason = "test support: shared by several test binaries, each using a subset"
)]

use af_core::id::Uuid7;
use afd_approval::Inbox;
use afd_bus::Handle;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TestDatabase, WorkspaceSeed};
use afd_state::FleetStatus;
use jiff::Timestamp;

#[path = "gate_lane_read.rs"]
mod read;

#[path = "gate_lane_seed.rs"]
mod seed;

pub(crate) use self::seed::{DELETE_FLEET, LOCK_FLEET};

/// The instant a fixture row is raised at, and identifiers are minted at.
///
/// October 2025, so on the database's clock every fixture gate has waited over a
/// year: nothing may treat it as expired.
pub(crate) const NOW: Timestamp = Timestamp::constant(1_760_000_000, 0);

/// The tenant every gate in this suite hangs from.
///
/// Fixed, readable and SHARED — see the module note. Its version-7 shape
/// passes typed identifier decoding.
const TENANT: &str = "0195b4ba-8d3a-7a11-8abc-000000000001";

/// A migrated database, a bus, and one fleet to hang gates from.
pub(crate) struct Lane {
    /// Owns the test database handle so [`Self::cleanup`] drops private databases.
    database: TestDatabase,
    pub(crate) pool: Db,
    /// The bus the lane's inbox and turns publish on, and the one its
    /// tests subscribe through.
    pub(crate) bus: Handle,
    pub(crate) inbox: Inbox,
    /// The fleet every seeded gate belongs to.
    pub(crate) fleet: Uuid7,
    /// Its workspace.
    pub(crate) workspace: Uuid7,
    /// Its tenant, shared by every lane in the suite.
    pub(crate) tenant: Uuid7,
}

impl Lane {
    /// A workspace and fleet of this test's OWN, under the shared tenant.
    ///
    /// Default constructor for fleet- and workspace-scoped tests on the shared
    /// lane database; deployment-wide assertions use [`Self::private`].
    /// Minting the pair costs three seeding statements and isolates concurrent
    /// workspace/fleet suites without per-test database setup.
    pub(crate) async fn isolated() -> Self {
        Self::open_in(TestDatabase::shared(), mint(), mint()).await
    }

    /// Point at the same gate store with no spare capacity for new turns.
    pub(crate) fn full_inbox(&self) -> Inbox {
        let full = afd_turns::Budgets {
            deployment_backlog: 0,
        };
        Inbox::new(
            self.pool.clone(),
            self.bus.clone(),
            afd_turns::Turns::for_tests(self.pool.clone(), self.bus.clone()).with_budgets(full),
        )
    }

    /// A freshly resolved gate and its open history entry must have the same
    /// Postgres writer, even if no consumer ever sees the wake notification.
    pub(crate) async fn assert_atomic_continuation(&self, action: &Uuid7) {
        let (decision, opened): (String, String) = sqlx::query_as(
            "SELECT g.xmin::text, t.xmin::text
             FROM fleet.approvals g
             JOIN loops.active_turns t ON t.fleet_id = g.fleet_id
              AND t.workspace_id = g.workspace_id AND t.resumes_turn_id = g.turn_id
              AND t.producer = $3 AND t.producer_key = g.action_id::text
             WHERE g.fleet_id = $1 AND g.action_id = $2
               AND g.resolved_at IS NOT NULL AND t.opened_at IS NOT NULL",
        )
        .bind(&self.fleet)
        .bind(action)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .fetch_one(&mut *self.connection().await)
        .await
        .expect("the gate and its continuation are visible");
        assert_eq!(decision, opened, "the same transaction committed both rows");
    }

    /// A private database for tests asserting over deployment-wide tables
    /// such as cluster system timers (`ISO-2`).
    pub(crate) async fn private() -> Self {
        let database = TestDatabase::create().await;
        let migrator = database.open(DbRole::Migrator, &[]).await;
        afd_db::Migrator::new()
            .run(&migrator)
            .await
            .expect("migrate private test database");
        migrator.close().await;
        Self::open_in(database, mint(), mint()).await
    }

    /// Drops the private database created by [`Self::private`].
    pub(crate) async fn cleanup(self) {
        self.database.cleanup().await;
    }

    /// Opens the lane over `workspace` and `fleet`, seeding both.
    pub(crate) async fn open_in(database: TestDatabase, workspace: Uuid7, fleet: Uuid7) -> Self {
        let pool = database.open(DbRole::Api, &[]).await;
        let bus = afd_bus::test_util::lane()
            .await
            .expect("the lane's NATS: run through make test-integration-rustd");

        let lane = Self {
            inbox: Inbox::new(
                pool.clone(),
                bus.clone(),
                afd_turns::Turns::for_tests(pool.clone(), bus.clone()),
            ),
            database,
            pool,
            bus,
            fleet,
            workspace,
            tenant: Uuid7::parse(TENANT).expect("the fixture tenant id is well formed"),
        };
        lane.seed_fleet().await;
        lane
    }

    /// One pooled connection, for the fixture's own reads and writes.
    pub(super) async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
        self.pool
            .acquire()
            .await
            .expect("the fixture database must answer")
    }

    /// Seeds the tenant, workspace and fleet every gate hangs from.
    async fn seed_fleet(&self) {
        let mut connection = self.connection().await;
        // Shared, so written under `ON CONFLICT` rather than through
        // `TenantSeed`, whose insert refuses a duplicate: whichever lane runs
        // first writes it, and every later one finds it there.
        sqlx::query(
            "INSERT INTO identity.tenants (id, name, created_at)
             VALUES ($1, 'fixture', now())
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(&self.tenant)
        .execute(&mut *connection)
        .await
        .expect("seeding a tenant");

        // Named after its own id, which `WorkspaceSeed` does by default:
        // `uq_workspaces_tenant_id_name` is unique per tenant, and every
        // isolated lane shares the tenant, so a constant name would collide.
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .insert(&mut *connection)
            .await
            .expect("seeding a workspace");

        FleetSeed::new(
            &self.fleet,
            &self.workspace,
            &self.tenant,
            FleetStatus::Active.as_str(),
        )
        .name("fixture-fleet")
        .insert(&mut *connection)
        .await
        .expect("seeding a fleet");
    }
}

/// A fresh identifier, so no two fixtures can name each other's rows.
///
/// Through `afd_db`'s minting helper rather than a local entropy draw: this
/// crate has no reason to depend on the crypto crate, and the helper already
/// shapes a value [`Uuid7`] accepts.
pub(crate) fn mint() -> Uuid7 {
    afd_db::test_util::mint_id()
}
