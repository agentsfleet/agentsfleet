//! Owned tenant, workspace and fleet fixtures against the lane database.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
#![allow(
    dead_code,
    reason = "test support: shared by several test binaries, each using a subset"
)]

use af_core::env::MapEnv;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, WorkspaceSeed};
use afd_db::{Db, PoolConfig};
use afd_fleet_lifecycle::Fleets;
use jiff::Timestamp;

/// A Postgres connection string nothing listens on.
const NOWHERE_DATABASE: &str = "postgres://runner:secret@127.0.0.1:1/agentsfleet";

/// The acquire budget knob a deployment sets, and a short value for it — not
/// so short the pool gives up before its first connect attempt answers, which
/// `afd_db` would classify as capacity rather than an unreachable datastore.
const ACQUIRE_TIMEOUT_KNOB: &str = "DATABASE_ACQUIRE_TIMEOUT_MS";
const ACQUIRE_TIMEOUT_MS: &str = "50";

/// The instant every fixture row is stamped with.
pub(crate) const NOW: Timestamp = Timestamp::constant(1_760_000_000, 0);

/// The name the lane's tenant and workspace carry.
const FIXTURE_NAME: &str = "fixture";

/// The fixture WRITES, in a file of their own.
///
/// A child module so it reaches this one's constants: the instant it stamps
/// is the lane's.
mod seed;

/// A migrated database and the store over it.
pub(crate) struct Lane {
    database: TestDatabase,
    pub(crate) pool: Db,
    pub(crate) fleets: Fleets,
    pub(crate) workspace: Uuid7,
    pub(crate) tenant: Uuid7,
}

impl Lane {
    pub(crate) async fn create() -> Self {
        let database = TestDatabase::shared();
        let pool = database.open(DbRole::Api, &[]).await;
        let fleets = Fleets::new(pool.clone());

        let lane = Self {
            tenant: mint(),
            workspace: mint(),
            database,
            pool,
            fleets,
        };
        lane.seed_tenant_and_workspace().await;
        lane
    }

    /// The same store, pointed at a Postgres nobody answers on.
    ///
    /// `Db::unreachable` opens no socket, so the store is built without a
    /// datastore anywhere near it and every acquire refuses as the transport
    /// class — the shape of the outage a wall's `hello` has to survive.
    pub(crate) fn with_dead_database() -> Fleets {
        let environment = MapEnv::from_pairs([
            (DbRole::Api.url_knob(), NOWHERE_DATABASE),
            (ACQUIRE_TIMEOUT_KNOB, ACQUIRE_TIMEOUT_MS),
        ]);
        let dead = Db::unreachable(
            &PoolConfig::resolve(&environment, DbRole::Api)
                .expect("the fixture connection string is well formed"),
        );
        Fleets::new(dead)
    }

    /// A second workspace under the same tenant, for the cross-workspace proofs.
    pub(crate) async fn another_workspace(&self) -> Uuid7 {
        let workspace = mint();
        WorkspaceSeed::new(&workspace, &self.tenant)
            .name("second")
            .at(NOW)
            .insert(&mut *self.connection().await)
            .await
            .expect("seeding a second workspace");
        workspace
    }

    /// How many rows `fleet.fleets` holds for one workspace.
    ///
    /// The orphan check: after a purge this must be what it was before, and a
    /// response assertion alone cannot say that.
    pub(crate) async fn fleet_count(&self, workspace: &Uuid7) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM fleet.fleets WHERE workspace_id = $1")
            .bind(workspace)
            .fetch_one(&mut *self.connection().await)
            .await
            .expect("counting fleets")
    }

    /// One column of one fleet row, as text, or `None` when the row is gone.
    pub(crate) async fn fleet_column(&self, fleet: &Uuid7, column: &str) -> Option<String> {
        // The column name is a literal from this suite, never input.
        let statement = sqlx::AssertSqlSafe(format!(
            "SELECT {column}::text FROM fleet.fleets WHERE id = $1"
        ));
        sqlx::query_scalar::<_, Option<String>>(statement)
            .bind(fleet)
            .fetch_optional(&mut *self.connection().await)
            .await
            .expect("reading a fleet column")
            .flatten()
    }

    /// Drops the database.
    pub(crate) async fn cleanup(self) {
        self.database.cleanup().await;
    }

    /// The lane's owner URL, for a change to a table of its schema.
    pub(crate) fn url(&self) -> String {
        self.database.url()
    }

    /// A pool as the lane's owner, for the scene a test sets around the code
    /// under test: rows `api_runtime` may not write, DDL, and the counts of
    /// tables it may not read. The caller closes it.
    ///
    /// Opened per call rather than held, so a lane that never sets such a
    /// scene keeps one pool's warm connections, not two.
    pub(crate) async fn owner(&self) -> Db {
        self.database.open(DbRole::Migrator, &[]).await
    }

    /// Deletes `fleet` from `workspace` the way production does: one
    /// transaction around [`afd_fleet_lifecycle::delete_locked`], committed
    /// only when it succeeds, then the live set expired.
    pub(crate) async fn delete(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> afd_fleet_lifecycle::Result<()> {
        let mut connection = self.connection().await;
        let mut transaction = sqlx::Acquire::begin(&mut *connection)
            .await
            .expect("the delete transaction opens");
        afd_fleet_lifecycle::delete_locked(&mut transaction, workspace, fleet).await?;
        transaction.commit().await.expect("the delete commits");
        Ok(())
    }

    /// One pooled connection, for the fixture's own reads and writes.
    pub(crate) async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
        self.pool
            .acquire()
            .await
            .expect("the fixture database must answer")
    }

    /// Seeds the tenant and the workspace every fixture fleet lands in.
    async fn seed_tenant_and_workspace(&self) {
        let mut connection = self.connection().await;
        TenantSeed::new(&self.tenant)
            .name(FIXTURE_NAME)
            .at(NOW)
            .insert(&mut *connection)
            .await
            .expect("seeding a tenant");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name(FIXTURE_NAME)
            .at(NOW)
            .insert(&mut *connection)
            .await
            .expect("seeding a workspace");
    }
}

/// A fresh identifier, so no two fixtures can name each other's rows.
pub(crate) fn mint() -> Uuid7 {
    let mut bytes = [0u8; af_core::id::ENTROPY_LEN];
    Entropy::new()
        .fill(&mut bytes)
        .expect("the host draws entropy");
    Uuid7::encode(NOW, bytes).expect("a well-formed identifier")
}
