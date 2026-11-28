//! The runner plane's request paths against the lane's migrated Postgres: an
//! enrolment, its beats, an operator's transitions and edits, and the reads
//! that answer them.
//!
//! Each test enrols runners of its own and asserts only on them. Global
//! liveness sweeps use isolated databases so another test's injected refusal
//! cannot intercept their work.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

mod connections;
mod cordon;
mod decision;
mod decision_races;
mod durable_policy;
mod faults;
mod lifecycle;
mod operator;
mod report_writes;
use afd_db::test_util::refusal;

use std::borrow::Cow;

use af_core::clock;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_api_wire::admin::RunnerEventItem;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::TestDatabase;
use afd_runner::{RunnerHistoryFilter, Runners};

/// The page size every history read here asks for: more than any test writes.
const HISTORY_PAGE: u32 = 20;

/// An enrolment for a Firecracker host, which takes no work until it has
/// reported ([`Fixture::host_reported`]).
fn enrolment() -> RegisterRequest<'static> {
    RegisterRequest {
        // A host of its own: an owner registers each host once.
        host_id: Cow::Owned(format!("host-{}.plane.test", afd_db::test_util::mint_id())),
        assigned_policy: AssignedPolicy {
            durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
            decision_model_id: None,
            sandbox_tier: SandboxTier::Firecracker,
            network_policy: NetworkPolicy::AllowAll,
            registry_allowlist: Vec::new(),
            worker_count: 1,
            extra_binds: Vec::new(),
        },
        labels: vec![Cow::Borrowed("plane")],
    }
}

/// The lane's database, a store over it, and the runners a test enrolled.
struct Fixture {
    lane: TestDatabase,
    database: Db,
    /// The lane owner's pool, for the rows a test stages and removes around
    /// the store; the store itself runs on [`Self::database`], the API login.
    owner: Db,
    runners: Runners,
    enrolled: Vec<Uuid7>,
}

impl Fixture {
    async fn create() -> Self {
        Self::from_lane(TestDatabase::shared()).await
    }

    /// Global sweeps must not encounter another test's intentional write refusal.
    async fn isolated() -> Self {
        let lane = TestDatabase::create().await;
        let owner = lane.open(DbRole::Migrator, &[]).await;
        afd_db::Migrator::new()
            .run(&owner)
            .await
            .expect("isolated liveness schema");
        owner.close().await;
        Self::from_lane(lane).await
    }

    async fn from_lane(lane: TestDatabase) -> Self {
        let database = lane.open(DbRole::Api, &[]).await;
        Self {
            runners: Runners::new(database.clone(), Entropy::new()),
            database,
            owner: lane.open(DbRole::Migrator, &[]).await,
            enrolled: Vec::new(),
            lane,
        }
    }

    /// Enrols one runner, remembered for cleanup.
    async fn enrol(&mut self) -> Uuid7 {
        let enrolled = self
            .runners
            .register(&enrolment(), "user_operator", clock::now())
            .await
            .expect("the enrolment lands");
        self.enrolled.push(enrolled.runner_id.clone());
        enrolled.runner_id
    }

    /// Stores the report a Firecracker host sends and the healthy verdict it
    /// earns, as its first beat would, without that beat's event: a runner
    /// the tests assign work to or lift from a cordon has reported already.
    async fn host_reported(&self, runner: &Uuid7) {
        let report = af_wire::runner::CapabilityReport {
            durable_tasks_v1: true,
            build_id: None,
            engine: af_wire::runner::SandboxEngine::Firecracker,
            isolation: af_wire::runner::Isolation::HardwareVm,
            kvm: af_wire::runner::Kvm::Usable,
            sandboxes_max: None,
        };
        let mut connection = self.owner.acquire().await.expect("an owner connection");
        sqlx::query(
            "UPDATE runner.runners SET capability_report = $2::jsonb, degraded_reason = NULL WHERE id = $1",
        )
        .bind(runner)
        .bind(serde_json::to_string(&report).expect("a report encodes"))
        .execute(&mut *connection)
        .await
        .expect("the host's report is stored");
    }

    /// The runner's whole history, newest first.
    async fn history(&self, runner: &Uuid7) -> Vec<RunnerEventItem<'static>> {
        let unfiltered = RunnerHistoryFilter::new(Vec::new(), None, None).expect("an open filter");
        self.runners
            .runner_history(runner, &unfiltered, None, HISTORY_PAGE)
            .await
            .expect("the history reads")
            .into_items()
    }

    async fn cleanup(self) {
        let mut connection = self.owner.acquire().await.expect("an owner connection");
        let ids: Vec<&Uuid7> = self.enrolled.iter().collect();
        sqlx::query("DELETE FROM runner.runners WHERE id = ANY($1)")
            .bind(&ids)
            .execute(&mut *connection)
            .await
            .expect("the enrolled runners clean up");
        drop(connection);
        drop(self.runners);
        self.database.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}
