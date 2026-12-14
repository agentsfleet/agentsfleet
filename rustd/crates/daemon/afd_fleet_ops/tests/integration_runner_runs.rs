//! Runner run-history proofs against the migrated Postgres schema.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::error_code;
use af_core::id::Uuid7;
use afd_api_wire::operator::{RunDestination, RunKind, RunOutcome};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet_ops::RunnerRunHistory;
use afd_state::sql::FLEET_STATUS_ACTIVE;
use jiff::Timestamp;

/// When the production fleet and then the canary fleet were installed.
const PRODUCTION_INSTALLED: Timestamp = Timestamp::constant(1_760_000_000, 10_000_000);
const CANARY_INSTALLED: Timestamp = Timestamp::constant(1_760_000_000, 11_000_000);

/// Two runners, three events on them, and five runs: `$6` holds four, `$7`
/// one. Events `$13` and `$15` are processed and received; `$14` failed.
const SEED: &str = r"
WITH inserted_runners AS (
    INSERT INTO runner.runners
      (id, host_id, token_hash, sandbox_tier, status, labels, network_policy,
       registry_allowlist, worker_count, run_version, durable_tasks_enabled,
       last_seen_at, created_at, updated_at, platform_owned)
    VALUES
      ($6, $16, $18, 'firecracker', 'active', '[]'::jsonb, 'deny_all_egress', '[]'::jsonb,
       1, 0, true, '2025-10-09 08:00:00.020+00', '2025-10-09 08:00:00.020+00', '2025-10-09 08:00:00.020+00', true),
      ($7, $17, $19, 'firecracker', 'active', '[]'::jsonb, 'deny_all_egress', '[]'::jsonb,
       1, 0, true, '2025-10-09 08:00:00.021+00', '2025-10-09 08:00:00.021+00', '2025-10-09 08:00:00.021+00', true)
), inserted_events AS (
    INSERT INTO loops.done_turns
      (thread_id, fleet_id, workspace_id, id, actor, kind, status, request_json, wall_ms,
       failure_reason, failure_detail, opened_at, settled_at, created_at)
    VALUES
      ($4, $4, $2, $13, 'user:a', 'chat', 'processed', '{}'::jsonb, 999,
       NULL, NULL, '2025-10-09 08:00:00.050+00', '2025-10-09 08:00:00.050+00',
       '2025-10-09 08:00:00.050+00'),
      ($5, $5, $3, $14, 'user:b', 'webhook', 'fleet_error', '{}'::jsonb, 2000,
       'provider_error', 'upstream refused', '2025-10-09 08:00:00.051+00', '2025-10-09 08:00:00.051+00',
       '2025-10-09 08:00:00.051+00')
), inserted_inbox AS (
    INSERT INTO loops.active_turns
      (thread_id, fleet_id, workspace_id, id, actor, kind, status, request_json,
       opened_at, created_at, updated_at)
    VALUES
      ($5, $5, $3, $15, 'user:c', 'chat', 'received', '{}'::jsonb,
       '2025-10-09 08:00:00.052+00', '2025-10-09 08:00:00.052+00',
       '2025-10-09 08:00:00.052+00')
)
INSERT INTO loops.runs
  (id, thread_id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at,
   posture, provider, model, last_metered_at, fencing_token, run_expires_at, status,
   created_at, updated_at)
SELECT v.id, v.fleet_id, v.runner_id, v.fleet_id, v.workspace_id, $1, v.turn_id,
       v.turn_created_at, v.posture, v.provider, v.model, v.created_at,
       v.fencing_token, v.expires_at, v.status, v.created_at, v.created_at
FROM (VALUES
  ($8, $6, $4, $2, $13, '2025-10-09 08:00:00.050+00'::timestamptz, 'platform', 'anthropic', 'model-a', 10, 2, 3, 1, '2025-10-09 08:00:00.130+00'::timestamptz, 'expired', '2025-10-09 08:00:00.100+00'::timestamptz),
  ($9, $6, $4, $2, $13, '2025-10-09 08:00:00.050+00', 'platform', 'anthropic', 'model-a', 20, 4, 6, 2, '2025-10-09 08:00:00.230+00', 'reported', '2025-10-09 08:00:00.200+00'),
  ($10, $6, $5, $3, $15, '2025-10-09 08:00:00.052+00', 'bring_your_own', 'openai', 'model-c', 30, 6, 9, 1, '2025-10-09 08:00:00.330+00', 'active', '2025-10-09 08:00:00.300+00'),
  ($11, $6, $5, $3, $14, '2025-10-09 08:00:00.051+00', 'platform', 'anthropic', 'model-b', 40, 8, 12, 1, '2025-10-09 08:00:00.330+00', 'reported', '2025-10-09 08:00:00.300+00'),
  ($12, $7, $4, $2, $13, '2025-10-09 08:00:00.050+00', 'platform', 'anthropic', 'model-a', 1, 0, 1, 3, '2025-10-09 08:00:00.430+00', 'reported', '2025-10-09 08:00:00.400+00')
) AS v(id, runner_id, fleet_id, workspace_id, turn_id, turn_created_at,
       posture, provider, model, input, cached, output, fencing_token, expires_at, status,
       created_at)
";

#[tokio::test]
async fn runner_run_history_pages_filters_and_scopes_cursors() {
    let fixtures = Fixtures::create().await;
    fixtures.seed().await;
    let history = RunnerRunHistory::new(fixtures.database.clone());
    let runner = &fixtures.runner_a;

    assert_history_pages(&history, &fixtures, runner).await;
    assert_history_filters(&history, &fixtures, runner).await;
    assert_history_refusals(&history, &fixtures, runner).await;
    fixtures.cleanup().await;
}

async fn assert_history_pages(history: &RunnerRunHistory, fixtures: &Fixtures, runner: &Uuid7) {
    let first = history
        .list(&fixtures.tenant, runner, None, None, None, 2)
        .await
        .expect("the first page reads");
    assert_eq!(first.total, 4);
    assert_eq!(
        ids(&first.items),
        [fixtures.run_4.as_str(), fixtures.run_3.as_str()]
    );
    let failed = first.items.first().expect("the failed row is present");
    let running = first.items.get(1).expect("the running row is present");
    assert_eq!(failed.outcome, RunOutcome::Failed);
    assert_eq!(
        failed.destination,
        RunDestination::Available,
        "a live fleet in the viewer's own account is a destination"
    );
    assert_eq!(failed.failure_label.as_deref(), Some("provider_error"));
    assert_eq!(running.outcome, RunOutcome::Running);
    assert_eq!(first.next_cursor.as_deref(), Some(fixtures.run_3.as_str()));

    let second = history
        .list(
            &fixtures.tenant,
            runner,
            None,
            None,
            Some(&fixtures.run_3),
            2,
        )
        .await
        .expect("the next page reads");
    assert_eq!(second.total, 4);
    assert_eq!(
        ids(&second.items),
        [fixtures.run_2.as_str(), fixtures.run_1.as_str()]
    );
    let succeeded = second.items.first().expect("the succeeded row is present");
    let expired = second.items.get(1).expect("the expired row is present");
    assert_eq!(succeeded.outcome, RunOutcome::Succeeded);
    assert_eq!(succeeded.kind, RunKind::Reassigned);
    assert_eq!(expired.outcome, RunOutcome::Expired);
}

async fn assert_history_filters(history: &RunnerRunHistory, fixtures: &Fixtures, runner: &Uuid7) {
    let production = history
        .list(
            &fixtures.tenant,
            runner,
            None,
            Some("production"),
            None,
            100,
        )
        .await
        .expect("fleet names match case-insensitively");
    assert_eq!(production.total, 2);
    assert_eq!(
        ids(&production.items),
        [fixtures.run_2.as_str(), fixtures.run_1.as_str()]
    );

    let secondary = history
        .list(
            &fixtures.tenant,
            runner,
            Some(&fixtures.workspace_b),
            None,
            None,
            100,
        )
        .await
        .expect("workspace filtering reads");
    assert_eq!(secondary.total, 2);
    assert_eq!(
        ids(&secondary.items),
        [fixtures.run_4.as_str(), fixtures.run_3.as_str()]
    );
}

async fn assert_history_refusals(history: &RunnerRunHistory, fixtures: &Fixtures, runner: &Uuid7) {
    for cursor in [&fixtures.foreign_run, &fixtures.run_2] {
        let workspace = (cursor == &fixtures.run_2).then_some(&fixtures.workspace_b);
        let refused = history
            .list(&fixtures.tenant, runner, workspace, None, Some(cursor), 50)
            .await
            .expect_err("a cursor outside this filtered runner stream is refused");
        assert_eq!(refused.code().as_str(), "UZ-REQ-001");
    }

    let missing = history
        .list(
            &fixtures.tenant,
            &fixtures.missing_runner,
            None,
            None,
            None,
            50,
        )
        .await
        .expect_err("an unknown runner is distinct from an empty history");
    assert_eq!(missing.code(), error_code::RUNNER_NOT_FOUND);
}

fn ids<'a>(items: &'a [afd_api_wire::operator::RunnerRunItem<'_>]) -> Vec<&'a str> {
    items.iter().map(|item| item.id.as_ref()).collect()
}

struct Fixtures {
    lane: TestDatabase,
    database: Db,
    tenant: Uuid7,
    workspace_a: Uuid7,
    workspace_b: Uuid7,
    fleet_a: Uuid7,
    fleet_b: Uuid7,
    runner_a: Uuid7,
    runner_b: Uuid7,
    run_1: Uuid7,
    run_2: Uuid7,
    run_3: Uuid7,
    run_4: Uuid7,
    foreign_run: Uuid7,
    missing_runner: Uuid7,
    event_a: Uuid7,
    event_b: Uuid7,
    event_c: Uuid7,
    host_a: String,
    host_b: String,
    hash_a: String,
    hash_b: String,
}

impl Fixtures {
    async fn create() -> Self {
        let lane = TestDatabase::shared();
        let suffix = mint_id();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            workspace_a: mint_id(),
            workspace_b: mint_id(),
            fleet_a: mint_id(),
            fleet_b: mint_id(),
            runner_a: mint_id(),
            runner_b: mint_id(),
            run_1: mint_id(),
            run_2: mint_id(),
            run_3: mint_id(),
            run_4: mint_id(),
            foreign_run: mint_id(),
            missing_runner: mint_id(),
            event_a: mint_id(),
            event_b: mint_id(),
            event_c: mint_id(),
            host_a: format!("host-a-{suffix}"),
            host_b: format!("host-b-{suffix}"),
            hash_a: format!("hash-a-{suffix}"),
            hash_b: format!("hash-b-{suffix}"),
            lane,
        }
    }

    async fn seed(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Operator test")
            .insert(&mut *connection)
            .await
            .expect("the operator projection fixture seeds");
        for (workspace, name) in [
            (&self.workspace_a, "primary"),
            (&self.workspace_b, "secondary"),
        ] {
            WorkspaceSeed::new(workspace, &self.tenant)
                .name(name)
                .insert(&mut *connection)
                .await
                .expect("the operator projection fixture seeds");
        }
        for (fleet, workspace, name, at) in [
            (
                &self.fleet_a,
                &self.workspace_a,
                "Production",
                PRODUCTION_INSTALLED,
            ),
            (&self.fleet_b, &self.workspace_b, "Canary", CANARY_INSTALLED),
        ] {
            FleetSeed::new(fleet, workspace, &self.tenant, FLEET_STATUS_ACTIVE)
                .name(name)
                .at(at)
                .insert(&mut *connection)
                .await
                .expect("the operator projection fixture seeds");
        }
        self.seed_runs(&mut connection).await;
    }

    /// The runners, events and runs [`SEED`] writes, bound in its `$n` order.
    async fn seed_runs(&self, connection: &mut sqlx::PgConnection) {
        let ids = [
            &self.tenant,
            &self.workspace_a,
            &self.workspace_b,
            &self.fleet_a,
            &self.fleet_b,
            &self.runner_a,
            &self.runner_b,
            &self.run_1,
            &self.run_2,
            &self.run_3,
            &self.run_4,
            &self.foreign_run,
            &self.event_a,
            &self.event_b,
            &self.event_c,
        ];
        let texts = [&self.host_a, &self.host_b, &self.hash_a, &self.hash_b];
        let seeded = texts.into_iter().fold(
            ids.into_iter()
                .fold(sqlx::query(SEED), sqlx::query::Query::bind),
            sqlx::query::Query::bind,
        );
        seeded
            .execute(connection)
            .await
            .expect("the operator projection fixture seeds");
    }

    async fn cleanup(self) {
        drop(self.database);
        self.lane.cleanup().await;
    }
}
