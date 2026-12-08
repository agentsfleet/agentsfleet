//! Each proof owns a runner and workspace; counts never inspect other tests.

use std::time::Duration;

use af_core::{clock, id::Uuid7};
use afd_db::{
    Db,
    config::DbRole,
    test_util::{FleetSeed, RunnerSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id},
};
use jiff::Timestamp;
use sqlx::{Connection as _, Postgres, Transaction};

use crate::rows::{self, POLICY, PlacedRunRow, RunRow};

/// How long a live seeded run has left.
pub(super) const LIVE_FOR: Duration = Duration::from_mins(1);

/// How far past its expiry a lapsed seeded run is.
pub(super) const LAPSED_BY: Duration = Duration::from_millis(1);

pub(super) struct Fixture {
    /// The API login's pool, which the code under test runs on.
    pub(super) db: Db,
    /// The lane owner's pool, for the rows a test seeds and removes around it.
    owner: Db,
    pub(super) runner: Uuid7,
    tenant: Uuid7,
    workspace: Uuid7,
    fleet: Uuid7,
    lane: TestDatabase,
}

impl Fixture {
    pub(super) async fn create(workers: i32) -> Self {
        let lane = TestDatabase::shared();
        let fixture = Self {
            db: lane.open(DbRole::Api, &[]).await,
            owner: lane.open(DbRole::Migrator, &[]).await,
            runner: mint_id(),
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
            lane,
        };
        let mut connection = fixture.owner.acquire().await.expect("seed connection");
        TenantSeed::new(&fixture.tenant)
            .name("capacity")
            .insert(&mut *connection)
            .await
            .expect("seed the capacity tenant");
        WorkspaceSeed::new(&fixture.workspace, &fixture.tenant)
            .insert(&mut *connection)
            .await
            .expect("seed the capacity workspace");
        RunnerSeed::new(
            &fixture.runner,
            afd_state::sql::RUNNER_STATUS_ACTIVE,
            POLICY,
        )
        .workers(workers)
        .insert(&mut *connection)
        .await
        .expect("seed isolated capacity host");
        FleetSeed::new(
            &fixture.fleet,
            &fixture.workspace,
            &fixture.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("capacity")
        .insert(&mut *connection)
        .await
        .expect("seed isolated capacity fleet");
        drop(connection);
        fixture
    }

    /// Places a new fleet's run on this host inside `tx`, live until `until`.
    pub(super) async fn place(&self, tx: &mut Transaction<'_, Postgres>, until: Timestamp) {
        rows::placed_run(
            tx,
            (&self.runner, &self.workspace, &self.tenant),
            PlacedRunRow {
                status: afd_state::sql::RUN_STATUS_ACTIVE,
                run_expires_at: until,
            },
        )
        .await;
    }

    pub(super) async fn runtime(&self, until: Timestamp) {
        let mut connection = self.owner.acquire().await.expect("runtime seed connection");
        rows::payload(
            &mut connection,
            RunRow {
                id: &mint_id(),
                runner: &self.runner,
                fleet: &self.fleet,
                workspace: &self.workspace,
                tenant: &self.tenant,
                status: afd_state::sql::RUN_STATUS_ACTIVE,
                expires_at: until,
                stamped_at: None,
            },
        )
        .await;
    }

    /// A park is a thread deadline, independent of the preceding run's status.
    pub(super) async fn park(&self, until: Timestamp) -> Uuid7 {
        use jiff_sqlx::ToSqlx as _;
        let mut connection = self.owner.acquire().await.expect("park seed connection");
        let fleet = mint_id();
        FleetSeed::new(
            &fleet,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("Park capacity")
        .insert(&mut *connection)
        .await
        .expect("seed a fleet distinct from the live run");
        sqlx::query(
            "INSERT INTO thread.threads \
             (id, fleet_id, last_runner_id, fencing_token, run_expires_at, \
              created_at, updated_at) \
             VALUES ($1, $1, $2, 1, clock_timestamp(), now(), now()) \
             ON CONFLICT (id) DO UPDATE SET last_runner_id = EXCLUDED.last_runner_id, \
               fencing_token = 1, run_expires_at = EXCLUDED.run_expires_at, \
               updated_at = now()",
        )
        .bind(&fleet)
        .bind(&self.runner)
        .execute(&mut *connection)
        .await
        .expect("seed this fleet's thread");
        sqlx::query(
            "INSERT INTO runner.parks (lane_id, runner_id, expires_at, created_at, updated_at) \
             VALUES ($1, $2, $3, now(), now()) \
             ON CONFLICT (lane_id) DO UPDATE SET runner_id = EXCLUDED.runner_id, \
               expires_at = EXCLUDED.expires_at, updated_at = now()",
        )
        .bind(&fleet)
        .bind(&self.runner)
        .bind(until.to_sqlx())
        .execute(&mut *connection)
        .await
        .expect("seed this fleet's park");
        fleet
    }

    pub(super) async fn capacity(
        &self,
        work: afd_runner::capacity::Work<'_>,
    ) -> afd_runner::capacity::Capacity {
        let mut connection = self.db.acquire().await.expect("capacity connection");
        let mut tx = connection.begin().await.expect("capacity transaction");
        let capacity = afd_runner::capacity::lock(&mut tx, &self.runner, work, None)
            .await
            .expect("locked census")
            .expect("seeded host exists");
        tx.rollback().await.expect("release capacity lock");
        capacity
    }

    /// Moves this host's runtime run to lapse `after` from now on the
    /// database clock, the clock the census compares against.
    pub(super) async fn lapse_runtime_in(&self, after: Duration) {
        let millis = i64::try_from(after.as_millis()).expect("a test interval fits");
        let mut connection = self.owner.acquire().await.expect("run update connection");
        sqlx::query(
            "UPDATE thread.runs \
             SET run_expires_at = clock_timestamp() + $2 * interval '1 millisecond' \
             WHERE runner_id = $1",
        )
        .bind(&self.runner)
        .bind(millis)
        .execute(&mut *connection)
        .await
        .expect("the runtime run's expiry moves");
    }

    pub(super) async fn try_assign(&self) -> bool {
        let mut connection = self.db.acquire().await.expect("assignment connection");
        let mut tx = connection.begin().await.expect("assignment transaction");
        // A fleet with no park on this host, so the assignment takes a worker.
        let fleet = mint_id();
        let capacity = afd_runner::capacity::lock(
            &mut tx,
            &self.runner,
            afd_runner::capacity::Work::Fleet(&fleet),
            None,
        )
        .await
        .expect("lock host")
        .expect("isolated host exists");
        let accepted = capacity.can_assign();
        if accepted {
            self.place(&mut tx, clock::after(capacity.now(), LIVE_FOR))
                .await;
        }
        tx.commit().await.expect("commit the guarded assignment");
        accepted
    }

    /// Takes the host row's lock on a connection of its own, the way a
    /// concurrent assignment on another replica holds it.
    pub(super) async fn lock_host(&self, tx: &mut Transaction<'_, Postgres>) {
        sqlx::query("SELECT 1 FROM runner.runners WHERE id = $1 FOR UPDATE")
            .bind(&self.runner)
            .execute(&mut **tx)
            .await
            .expect("the competing assignment locks the host");
    }

    pub(super) async fn cleanup(self) {
        let mut connection = self.owner.acquire().await.expect("cleanup connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("remove only this test's rows");
        sqlx::query("DELETE FROM runner.runners WHERE id = $1")
            .bind(self.runner)
            .execute(&mut *connection)
            .await
            .expect("remove only this test's host");
        drop(connection);
        self.db.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}
