//! Shared fixture for host-connection heartbeat integration proofs.

use std::borrow::Cow;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_auth::digest::Digest;
use afd_db::{
    Db,
    config::DbRole,
    test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id},
};
use afd_runner::Runners;

pub(super) const TEST_RUN_NANOS_PER_SEC: i64 = 10_000;

pub(super) struct HeartbeatFixture {
    pub(super) lane: TestDatabase,
    pub(super) db: Db,
    pub(super) cleanup: OwnedRows,
    pub(super) runners: Runners,
    pub(super) tenant: Uuid7,
    pub(super) workspace: Uuid7,
    pub(super) runner_id: Uuid7,
    pub(super) digest: Digest,
}

impl HeartbeatFixture {
    pub(super) async fn create(worker_count: u32) -> Self {
        Self::create_in_lane(TestDatabase::shared(), worker_count).await
    }

    pub(super) async fn create_in_lane(lane: TestDatabase, worker_count: u32) -> Self {
        let db = lane.open(DbRole::Api, &[]).await;
        let mut cleanup = OwnedRows::new(&lane);
        let tenant = mint_id();
        let workspace = mint_id();
        let tag = format!("host-heartbeat-{}", mint_id());
        let now = clock::now();
        // Run history and usage survive tenant deletion.
        cleanup.record(
            "DELETE FROM billing.usage_daily WHERE tenant_id = $1",
            &tenant,
        );
        cleanup.record(
            "DELETE FROM billing.usage_events WHERE tenant_id = $1",
            &tenant,
        );
        cleanup.record("DELETE FROM loops.runs WHERE tenant_id = $1", &tenant);
        cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
        cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

        let mut conn = db.acquire().await.expect("pooled conn");
        TenantSeed::new(&tenant)
            .at(now)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .at(now)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        drop(conn);

        let runners = Runners::new(db.clone(), Entropy::new());
        let enrolled = runners
            .register(
                &RegisterRequest {
                    host_id: Cow::Owned(format!("{tag}-host")),
                    assigned_policy: AssignedPolicy {
                        durable_tasks_enabled: false,
                        decision_model_id: None,
                        sandbox_tier: SandboxTier::Firecracker,
                        network_policy: NetworkPolicy::AllowAll,
                        registry_allowlist: Vec::new(),
                        worker_count,
                    },
                    labels: vec![Cow::Borrowed(tag.as_str())],
                },
                "fixture:operator",
                now,
            )
            .await
            .expect("register runner");
        let digest = Digest::of_minted(enrolled.token.expose());
        Self {
            lane,
            db,
            cleanup,
            runners,
            tenant,
            workspace,
            runner_id: enrolled.runner_id,
            digest,
        }
    }

    pub(super) async fn seed_attempts(
        &self,
        conn_id: &Uuid7,
        count: usize,
        started_ago_secs: i64,
    ) -> Vec<(Uuid7, Uuid7)> {
        let now = clock::now();
        let mut conn = self.db.acquire().await.expect("pooled conn");
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let fleet = mint_id();
            let run_id = mint_id();
            let turn_id = mint_id();
            FleetSeed::new(
                &fleet,
                &self.workspace,
                &self.tenant,
                afd_state::sql::FLEET_STATUS_ACTIVE,
            )
            .name(&format!("heartbeat-fleet-{fleet}"))
            .at(now)
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
            sqlx::query(
                "INSERT INTO loops.runs \
                 (id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, turn_id, \
                  turn_created_at, posture, provider, model, last_metered_at, fencing_token, \
                  run_expires_at, status, created_at, updated_at) \
                 VALUES ($1, $4, $2, $3, $4, $5, $6, $7, clock_timestamp(), 'platform', 'openai', \
                         'gpt-4o-mini', clock_timestamp() - make_interval(secs => $8), 1, \
                         clock_timestamp() + interval '45 seconds', $9, \
                         clock_timestamp() - make_interval(secs => $8), clock_timestamp())",
            )
            .bind(&run_id)
            .bind(&self.runner_id)
            .bind(conn_id)
            .bind(&fleet)
            .bind(&self.workspace)
            .bind(&self.tenant)
            .bind(&turn_id)
            .bind(started_ago_secs)
            .bind(afd_state::sql::RUN_STATUS_ACTIVE)
            .execute(&mut *conn)
            .await
            .expect("seed active attempt");
            sqlx::query(
                "UPDATE loops.threads \
                 SET last_runner_id = $2, active_connection_id = $3, active_run_id = $4, \
                     status = $5, fencing_token = 1, \
                     run_expires_at = clock_timestamp() + interval '45 seconds', \
                     ready_at = NULL, updated_at = clock_timestamp() \
                 WHERE id = $1",
            )
            .bind(&fleet)
            .bind(&self.runner_id)
            .bind(conn_id)
            .bind(&run_id)
            .bind(af_core::lane::status::RUNNING)
            .execute(&mut *conn)
            .await
            .expect("seed active lane");
            out.push((fleet, run_id));
        }
        out
    }

    pub(super) async fn cleanup(mut self) {
        self.cleanup.finish().await.expect("cleanup rows");
        self.db.close().await;
        self.lane.cleanup().await;
    }
}
