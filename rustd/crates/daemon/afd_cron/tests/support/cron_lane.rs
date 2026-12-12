//! The lane's Postgres and NATS, and the row chain a schedule hangs from.

#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
#![allow(
    dead_code,
    reason = "test support: shared by several test binaries, each using a subset"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_cron::{NewSchedule, Refused, Schedule, Schedules, Source};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use jiff::Timestamp;

pub(crate) const SEED_AT: Timestamp = Timestamp::constant(1_760_000_000, 0);
const FLEET_ACTIVE: &str = "active";

pub(crate) struct CronLane {
    lane: TestDatabase,
    pub(crate) database: Db,
    pub(crate) bus: afd_bus::Handle,
    pub(crate) store: Schedules,
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
}

impl CronLane {
    pub(crate) async fn open() -> Self {
        af_core::test_util::trace::install_subscriber();
        let lane = TestDatabase::shared();
        let database = lane.open(DbRole::Api, &[]).await;
        let bus = afd_bus::test_util::lane()
            .await
            .expect("the lane's NATS: run through make test-integration-rustd");
        let seeded = Self {
            lane,
            store: Schedules::new(database.clone(), Entropy::new()).with_bus(bus.clone()),
            database,
            bus,
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
        };
        seeded.seed_fleet().await;
        seeded
    }

    pub(crate) fn fleet_id(&self) -> Uuid7 {
        self.fleet.clone()
    }

    pub(crate) fn workspace_id(&self) -> Uuid7 {
        self.workspace.clone()
    }

    pub(crate) fn token() -> Uuid7 {
        mint_id()
    }

    pub(crate) async fn create(&self, cron: &str) -> Schedule {
        self.try_create(cron)
            .await
            .expect("the fixture's own create must be admitted")
    }

    pub(crate) async fn try_create(&self, cron: &str) -> Result<Schedule, Refused> {
        let fleet = self.fleet_id();
        self.store
            .create(
                &self.workspace_id(),
                NewSchedule {
                    fleet: &fleet,
                    source: Source::Api,
                    cron,
                    timezone: "UTC",
                    message: "run the nightly repair",
                    once: false,
                    exact_timing: false,
                    max_iterations: None,
                    daemon: true,
                },
                SEED_AT,
            )
            .await
            .expect("the lane's Postgres must answer")
    }

    pub(crate) fn turns(&self) -> afd_turns::Turns {
        afd_turns::Turns::for_tests(self.database.clone(), self.bus.clone())
    }

    pub(crate) async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
        self.database
            .acquire()
            .await
            .expect("the lane's Postgres must answer")
    }

    pub(crate) async fn count(&self) -> i64 {
        let mut connection = self.connection().await;
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM fleet.schedules WHERE fleet_id = $1")
            .bind(&self.fleet)
            .fetch_one(&mut *connection)
            .await
            .expect("counting this fleet's schedules")
    }

    async fn seed_fleet(&self) {
        let mut connection = self.connection().await;
        TenantSeed::new(&self.tenant)
            .name("cron-fixture")
            .at(SEED_AT)
            .insert(&mut *connection)
            .await
            .expect("seeding a tenant");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .at(SEED_AT)
            .insert(&mut *connection)
            .await
            .expect("seeding a workspace");
        FleetSeed::new(&self.fleet, &self.workspace, &self.tenant, FLEET_ACTIVE)
            .name("Support triage")
            .at(SEED_AT)
            .insert(&mut *connection)
            .await
            .expect("seeding a fleet");
        let _ = &self.lane;
    }
}
