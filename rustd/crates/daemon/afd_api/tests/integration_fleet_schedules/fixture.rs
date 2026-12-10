//! One tenant, one owned workspace, one fleet and one API key per test, seeded
//! straight into the migrated schema and torn down by deleting the tenant.

use af_core::id::Uuid7;
use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    ApiKeySeed, FleetSeed, TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id,
};

use super::NIGHTLY;

pub(super) struct Fixture {
    lane: TestDatabase,
    pub(super) database: Db,
    subject: &'static str,
    tenant: Uuid7,
    pub(super) workspace: Uuid7,
    pub(super) fleet: Uuid7,
    user: Uuid7,
    key: Uuid7,
    pub(super) token: String,
}

impl Fixture {
    pub(super) async fn create(subject: &'static str) -> Self {
        let lane = TestDatabase::shared();
        let token_bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            subject,
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
            user: mint_id(),
            key: mint_id(),
            token: format!("agt_t{token_bits}"),
            lane,
        }
    }

    pub(super) fn collection(&self) -> String {
        format!(
            "/v1/workspaces/{}/fleets/{}/schedules",
            self.workspace.as_str(),
            self.fleet.as_str()
        )
    }

    pub(super) fn one(&self, schedule: &str) -> String {
        format!("{}/{schedule}", self.collection())
    }

    pub(super) async fn seed(&self) {
        let digest = Digest::of(&Presented::new(&self.token).expect("the token is valid"));
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Fleet schedules")
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name("schedules")
            .insert(&mut *connection)
            .await
            .expect("its workspace seeds");
        UserSeed::new(
            &self.user,
            &self.tenant,
            self.subject,
            "schedules-live@example.test",
        )
        .insert(&mut *connection)
        .await
        .expect("its person seeds");
        ApiKeySeed::new(&self.key, &self.tenant, digest.as_str(), self.subject)
            .insert(&mut *connection)
            .await
            .expect("its API key seeds");

        FleetSeed::new(
            &self.fleet,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("schedules-fixture-fleet")
        .at(afd_db::test_util::SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the fleet seeds");
    }

    /// Seeds `count` schedules with `source` (`api` or `fleet`) plus active timer rows.
    pub(super) async fn fill_schedules_with_source(&self, count: usize, source: &str) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        for _ in 0..count {
            let schedule_id = mint_id();
            sqlx::query(
                "INSERT INTO fleet.schedules \
                   (id, fleet_id, source, cron_expression, timezone, \
                    message, once, exact_timing, max_iterations, daemon, \
                    desired_status, resource_version, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, 'UTC', 'seeded', false, false, NULL, true, \
                         'active', 1, now(), now())",
            )
            .bind(&schedule_id)
            .bind(&self.fleet)
            .bind(source)
            .bind(NIGHTLY)
            .execute(&mut *connection)
            .await
            .expect("a seeded schedule row");
            sqlx::query(
                "INSERT INTO thread.timers \
                   (id, workspace_id, fleet_id, thread_id, schedule_id, timer_type, prompt, \
                    fire_at, cancel_condition, cron_expression, timezone, exact_timing, \
                    fired_count, daemon, created_at, updated_at) \
                 VALUES ($1, $2, $3, $3, $4, 'cron', 'seeded', \
                         now() + interval '1 hour', 'never', $5, 'UTC', false, \
                         0, true, now(), now())",
            )
            .bind(mint_id())
            .bind(&self.workspace)
            .bind(&self.fleet)
            .bind(&schedule_id)
            .bind(NIGHTLY)
            .execute(&mut *connection)
            .await
            .expect("a seeded timer row");
        }
    }

    pub(super) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped tenant cleans up");
        let _ = self.lane;
    }
}
