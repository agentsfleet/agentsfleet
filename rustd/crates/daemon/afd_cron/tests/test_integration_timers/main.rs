//! Multi-replica PostgreSQL timer dispatcher contention and NATS-outage fallback proofs.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod bounded;
mod contention;
mod fencing;
mod retries;

use af_core::id::Uuid7;
use afd_cron::{CancelCondition, NewTimer, Timer, TimerStore, TimerType};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_db::{Db, DbRole};
use jiff::Timestamp;

const SEEDED_AT: Timestamp = Timestamp::constant(1_760_000_000, 0);

/// `TimerDispatcher` polls the shared `loops.timers` table cluster-wide, so
/// concurrent dispatcher tests inside one process must serialize their claims.
pub(crate) static DISPATCHER_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) struct TimerFixture {
    handle: TestDatabase,
    pub(crate) database: Db,
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
}

impl TimerFixture {
    pub(crate) async fn seed() -> Self {
        let handle = TestDatabase::shared();
        let database = handle.open(DbRole::Api, &[]).await;
        let tenant = mint_id();
        let workspace = mint_id();
        let fleet = mint_id();
        let mut conn = database.acquire().await.expect("pooled connection");
        // Cancel any lingering due test timers left by earlier non-cleaning binaries
        // in the shared Postgres lane so dispatcher claim counts measure only this test.
        sqlx::query(
            "UPDATE loops.timers SET cancelled_at = statement_timestamp() \
             WHERE fired_at IS NULL AND cancelled_at IS NULL",
        )
        .execute(&mut *conn)
        .await
        .expect("quiesce prior test timers");
        TenantSeed::new(&tenant)
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&fleet, &workspace, &tenant, "active")
            .name("timers-integration-fixture")
            .at(SEEDED_AT)
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
        Self {
            handle,
            database,
            tenant,
            workspace,
            fleet,
        }
    }

    pub(crate) async fn turn_count(&self) -> i64 {
        let mut conn = self.database.acquire().await.expect("pooled connection");
        sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM loops.active_turns WHERE fleet_id = $1 AND producer IS NOT NULL) \
                  + (SELECT count(*) FROM loops.done_turns WHERE fleet_id = $1 AND producer IS NOT NULL)",
        )
        .bind(&self.fleet)
        .fetch_one(&mut *conn)
        .await
        .expect("count turns")
    }

    pub(crate) async fn cleanup(self) {
        for (sql, id) in [
            ("DELETE FROM fleet.fleets WHERE id = $1", &self.fleet),
            (
                "DELETE FROM identity.workspaces WHERE id = $1",
                &self.workspace,
            ),
            ("DELETE FROM identity.tenants WHERE id = $1", &self.tenant),
        ] {
            sqlx::query(sql)
                .bind(id)
                .execute(&mut *self.database.acquire().await.expect("pooled connection"))
                .await
                .expect("timer fixture cleanup delete");
        }
        self.handle.cleanup().await;
    }
}

pub(crate) async fn create_oneshot(
    store: &TimerStore,
    fixture: &TimerFixture,
    prompt: &str,
    fire_at: Timestamp,
) -> Timer {
    store
        .create(NewTimer {
            id: None,
            workspace_id: Some(&fixture.workspace),
            fleet_id: Some(&fixture.fleet),
            thread_id: Some(&fixture.fleet),
            schedule_id: None,
            durable_task_id: None,
            timer_type: TimerType::OneShot,
            prompt,
            fire_at,
            cancel_condition: CancelCondition::Never,
            cancel_sender_id: None,
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
            created_by_run_id: None,
        })
        .await
        .expect("create oneshot timer")
}

pub(crate) async fn read_timer_fired(
    database: &Db,
    id: &Uuid7,
) -> (Option<jiff_sqlx::Timestamp>, i32) {
    sqlx::query_as("SELECT fired_at, fired_count FROM loops.timers WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *database.acquire().await.expect("pooled connection"))
        .await
        .expect("read timer fired state")
}
