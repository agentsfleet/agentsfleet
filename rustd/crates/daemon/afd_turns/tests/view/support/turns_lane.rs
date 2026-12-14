//! The lane's database, a connection to the lane's NATS, and the rows every
//! event hangs from.
//!
//! `thread.turns` has foreign keys into the fleet's `thread.threads` row and
//! `identity.workspaces`, so no history test can seed a single row without first
//! seeding a tenant, a workspace and a fleet (which writes its thread). That chain is here rather than in
//! each suite, because getting it wrong fails with a constraint violation that
//! names a table the test never mentions.
//!
//! # Isolation, and what replaces it
//!
//! Postgres is the SHARED lane database — `TestDatabase::shared`, never a
//! database per test, for the reason `make/test-integration-rustd.mk` states at
//! length: a database per test meant applying forty-seven schema files per test.
//! What replaces isolation is that every fixture mints its OWN workspace and
//! fleet identifiers, so two suites running in parallel address disjoint rows.
//! The bus is one lane NATS connection per fixture, and a fleet's frames ride
//! subjects named for that fleet, so no fixture hears another's.

#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
#![expect(
    dead_code,
    reason = "test support: shared by two test binaries, each using a subset"
)]

use af_core::id::Uuid7;
use std::time::Duration;

use afd_bus::Handle;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

/// How long a frame crossing the bus is given before the test fails.
pub(crate) const DELIVERY_BUDGET: Duration = Duration::from_secs(5);

/// A tenant, a workspace and a fleet nothing else in the suite addresses, over
/// the live database and the lane's NATS.
pub(crate) struct TurnsLane {
    lane: TestDatabase,
    pub(crate) database: Db,
    pub(crate) bus: Handle,
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
}

impl TurnsLane {
    /// Opens the database and a bus, and seeds the row chain a fleet event needs.
    pub(crate) async fn open() -> Self {
        let lane = TestDatabase::shared();
        let database = lane.open(DbRole::Api, &[]).await;
        let bus = afd_bus::test_util::lane()
            .await
            .expect("the lane's NATS: run through make test-integration-rustd");

        let seeded = Self {
            lane,
            database,
            bus,
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
        };
        seeded.seed_fleet().await;
        seeded
    }

    /// The turn ledger every producer in this suite writes through.
    ///
    /// Built from the lane's own pool and bus, so a test names what it is
    /// exercising rather than restating how a ledger is assembled.
    pub(crate) fn turns(&self) -> afd_turns::Turns {
        afd_turns::Turns::for_tests(self.database.clone(), self.bus.clone())
    }

    /// The ledger over its own pool whose statements give up on a held lock
    /// after `lock_timeout` rather than the API login's own bound, so a test
    /// holding a table can fail one read without stalling the rest of the lane.
    pub(crate) async fn turns_waiting_at_most(&self, lock_timeout: &str) -> afd_turns::Turns {
        let base = self.lane.api_url();
        let joiner = if base.contains('?') { '&' } else { '?' };
        // `-c lock_timeout=<bound>`, percent-encoded as a URL query value.
        let url = format!("{base}{joiner}options=-c%20lock_timeout%3D{lock_timeout}");
        let database = self
            .lane
            .open(DbRole::Api, &[(DbRole::Api.url_knob(), &url)])
            .await;
        afd_turns::Turns::for_tests(database, self.bus.clone())
    }

    /// A connection as the lane's owner, which may lock any table.
    pub(crate) async fn owner(&self) -> sqlx::PgConnection {
        <sqlx::PgConnection as sqlx::Connection>::connect(&self.lane.url())
            .await
            .expect("the lane owner must accept a connection")
    }

    /// A pooled connection, or a failed test.
    pub(crate) async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
        self.database
            .acquire()
            .await
            .expect("the lane database must hand over a connection")
    }

    /// Writes one opened and settled `thread.turns` event, as a runner's report
    /// leaves it. Under an admitted turn's id it opens that turn in place,
    /// once; any other id is a fresh row with no producer.
    ///
    /// `created_at` is a parameter rather than a clock read: every claim these
    /// suites make about a `since` window is a claim about ROW TIMESTAMPS, and
    /// a fixture that stamped rows with "now" could only ever seed one instant.
    pub(crate) async fn seed_event(&self, turn_id: &Uuid7, created_at: Timestamp) {
        let mut connection = self.connection().await;
        let moved: Option<Uuid7> = sqlx::query_scalar(
            "WITH moved AS (
                 DELETE FROM loops.active_turns WHERE id = $1 RETURNING *
             )
             INSERT INTO loops.done_turns
               (id, sequence, thread_id, fleet_id, workspace_id, actor, kind, status,
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
                resumes_turn_id, run_fence, input_run_id, input_fence,
                opened_at, interpreted_at, settled_at,
                durable_task_id, durable_task_generation, durable_task_activity,
                durable_task_activity_sequence, opening_counted, created_at)
             SELECT m.id, m.sequence, m.thread_id, m.fleet_id, m.workspace_id, m.actor, m.kind, 'completed',
                    m.producer, m.producer_key, m.payload_digest, m.request_json,
                    m.reply_provider, m.reply_address, m.resumes_turn_id, m.run_fence,
                    m.input_run_id, m.input_fence, $2, m.interpreted_at, $2,
                    m.durable_task_id, m.durable_task_generation, m.durable_task_activity,
                    m.durable_task_activity_sequence, (m.opened_at IS NOT NULL), $2
             FROM moved m
             RETURNING id",
        )
        .bind(turn_id)
        .bind(created_at.to_sqlx())
        .fetch_optional(&mut *connection)
        .await
        .expect("settling an inbox turn in fixture");
        if moved.is_none() {
            sqlx::query(
                "INSERT INTO loops.done_turns
                   (thread_id, fleet_id, workspace_id, id, actor, kind, status,
                    request_json, opened_at, settled_at, created_at)
                 VALUES ($1, $1, $2, $3, 'steer:api', 'chat', 'completed',
                         '{}'::jsonb, $4, $4, $4)
                 ON CONFLICT (id) DO NOTHING",
            )
            .bind(&self.fleet)
            .bind(&self.workspace)
            .bind(turn_id)
            .bind(created_at.to_sqlx())
            .execute(&mut *connection)
            .await
            .expect("seeding a fleet event");
        }
    }

    /// Whether the lane holds a row under `turn_id`.
    pub(crate) async fn has_event(&self, turn_id: &Uuid7) -> bool {
        let mut connection = self.connection().await;
        let count: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM loops.active_turns
                      WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL)
                  + (SELECT count(*) FROM loops.done_turns
                      WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL)",
        )
        .bind(&self.fleet)
        .bind(turn_id)
        .fetch_one(&mut *connection)
        .await
        .expect("the count must run");
        count > 0
    }

    /// Drops the database this handle created, if it created one.
    ///
    /// A no-op on the shared lane, which this fixture does not own. Called
    /// unconditionally anyway: the call is how a test says it is finished.
    pub(crate) async fn cleanup(self) {
        self.lane.cleanup().await;
    }

    /// Seeds the tenant, workspace and fleet every event hangs from.
    async fn seed_fleet(&self) {
        let mut connection = self.connection().await;
        TenantSeed::new(&self.tenant)
            .at(SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("seeding a tenant");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .at(SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("seeding a workspace");
        FleetSeed::new(&self.fleet, &self.workspace, &self.tenant, FLEET_ACTIVE)
            .name("events-fixture-fleet")
            .at(SEEDED_AT)
            .insert(&mut *connection)
            .await
            .expect("seeding a fleet");
    }
}

/// The instant the fixture rows are stamped with.
///
/// Fixed rather than "now": these rows are the SCAFFOLD, never the subject, and
/// a fixed stamp keeps a `since` window readable against the row timestamps a
/// test chooses for itself.
const SEEDED_AT: Timestamp = Timestamp::constant(1_700_000_000, 0);

/// The status the fixture fleet is seeded live under.
const FLEET_ACTIVE: &str = "active";
