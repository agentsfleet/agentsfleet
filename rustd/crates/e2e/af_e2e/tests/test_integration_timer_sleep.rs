//! Dimension 2.5: a sleeping turn releases its runner slot immediately and
//! resumes when `TimerDispatcher` fires the armed PostgreSQL timer.
//!
//! Runs the real `afr_supervisor` + `afr_agent::Loop` + `guffbolt` hosted
//! catalog against a real booted `agentsfleetd` (`cron:timers` supervised over
//! live PostgreSQL and NATS) using an API-only engine so it executes on both
//! macOS and Linux without KVM.
#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test target: unmet preconditions and transcript assertions fail loudly"
)]

use std::io;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_wire::runner::{Isolation, SandboxEngine};
use afd_state::sql::RUN_STATUS_ACTIVE;
use afr_engine::{
    Cap, Capabilities, Engine, Granted, HostProbe, Limits, REQUIRED_CONTROLLERS, ResourceFacts,
    Sandbox, SandboxSpec, Sweep, Swept,
};
use afr_supervisor::config::{
    ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
};
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;
use sqlx::Row as _;
use tokio_util::sync::CancellationToken;

use crate::e2e::{Scenario, scenario};
use crate::fake_model::{FakeModel, call, say};
use crate::reads::event_column;

/// Maximum time to wait for a turn or timer transition.
const DEADLINE: Duration = Duration::from_secs(30);
/// Poll interval for database assertions.
const POLL: Duration = Duration::from_millis(50);
/// Prompt armed in the one-shot sleep timer.
const SLEEP_PROMPT: &str = "Resume after 2s sleep";
/// Answer written by the follow-up turn after the timer fires.
const WAKE_ANSWER: &str = "Awake after timer fire!";

#[derive(Debug)]
struct ApiOnlyEngine;

#[async_trait::async_trait]
impl Engine for ApiOnlyEngine {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            engine: SandboxEngine::Firecracker,
            isolation: Isolation::HardwareVm,
            parks: &[],
            snapshots: false,
            resources: ResourceFacts {
                memory: Cap::Absent,
                cpu: Cap::Absent,
                pids: Cap::Absent,
                disk: Cap::Absent,
            },
        }
    }

    fn grant(&self, _limits: Limits) -> afr_engine::Result<Granted> {
        Err(io::Error::other("API-only timer sleep test does not grant sandboxes").into())
    }

    fn admission_bound(&self) -> Option<afr_engine::AdmissionBound> {
        None
    }

    async fn prepare(&self, _spec: SandboxSpec<'_>) -> afr_engine::Result<Box<dyn Sandbox>> {
        Err(io::Error::other("API-only timer sleep test does not prepare sandboxes").into())
    }

    async fn sweep(&self, _scope: Sweep<'_>) -> afr_engine::Result<Swept> {
        Ok(Swept::default())
    }
}

#[derive(Debug)]
struct ApiOnlyAgent(afr_agent::Loop);

#[async_trait::async_trait]
impl afr_agent::AgentEngine for ApiOnlyAgent {
    fn admit(
        &self,
        policy: &af_wire::policy::ExecutionPolicy<'_>,
    ) -> afr_agent::Result<afr_agent::Needs> {
        let _ = self.0.admit(policy)?;
        Ok(afr_agent::Needs { sandbox: false })
    }

    async fn run(&self, run: afr_agent::AgentRun<'_>) -> afr_agent::Result<afr_agent::RunOutput> {
        self.0.run(run).await
    }
}

pub(crate) fn spawn_api_runner(
    scene: &Scenario,
    home: &std::path::Path,
    model: FakeModel,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<afr_supervisor::Result<()>> {
    let home_dir = home.to_string_lossy().into_owned();
    let stream_origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let root = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_STREAM_URL, stream_origin.as_str()),
        (ENV_STREAM_CA, root.as_str()),
        (ENV_RUNNER_TOKEN, scene.token.as_str()),
        (ENV_STORAGE_HOME, home_dir.as_str()),
    ]);
    let (config, storage) = afr_supervisor::boot(&env).expect("scenario runner env is valid");
    let network = af_egress::Network::new().expect("egress network builds");
    let agent = ApiOnlyAgent(afr_agent::Loop::new(
        afr_tools::Catalog::hosted(Arc::new(network)),
        model,
    ));
    let probe = HostProbe {
        cgroup_controllers: REQUIRED_CONTROLLERS.map(str::to_owned).to_vec(),
        kvm: af_wire::runner::Kvm::Absent,
        toolbox_filesystem: true,
        workspace_direct_io: None,
        egress: false,
    };
    tokio::spawn(async move {
        afr_supervisor::run(
            &config,
            storage,
            Box::new(ApiOnlyEngine),
            Box::new(agent),
            probe,
            shutdown,
        )
        .await
    })
}

pub(crate) async fn wait_turn_status(scene: &Scenario, turn_id: &Uuid7, expected: &str) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while tokio::time::Instant::now() < deadline {
        if event_column(scene, turn_id, "status").await.as_deref() == Some(expected) {
            return;
        }
        tokio::time::sleep(POLL).await;
    }
    let observed = event_column(scene, turn_id, "status").await;
    panic!("turn {turn_id} did not reach status {expected:?} (last={observed:?})");
}

async fn active_runs_for_fleet(scene: &Scenario) -> i64 {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    sqlx::query_scalar("SELECT count(*) FROM loops.runs WHERE fleet_id = $1 AND status = $2")
        .bind(&scene.fleet)
        .bind(RUN_STATUS_ACTIVE)
        .fetch_one(&mut *conn)
        .await
        .expect("active run count query succeeds")
}

async fn timer_state(scene: &Scenario) -> (String, bool, bool, i32) {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    let row = sqlx::query(
        "SELECT timer_type, fired_at IS NOT NULL AS fired, cancelled_at IS NOT NULL AS cancelled, \
                fired_count \
           FROM loops.timers \
          WHERE fleet_id = $1 \
          ORDER BY created_at DESC \
          LIMIT 1",
    )
    .bind(&scene.fleet)
    .fetch_one(&mut *conn)
    .await
    .expect("armed timer row exists");
    (
        row.try_get("timer_type").expect("timer_type"),
        row.try_get("fired").expect("fired"),
        row.try_get("cancelled").expect("cancelled"),
        row.try_get("fired_count").expect("fired_count"),
    )
}

pub(crate) async fn wait_follow_up_turn(scene: &Scenario) -> (Uuid7, String) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("db conn");
        let row = sqlx::query(
            "SELECT id, status, COALESCE(answer_text, '') AS answer \
               FROM loops.done_turns \
              WHERE fleet_id = $1 AND id <> $2 AND producer = $3 \
              ORDER BY created_at DESC \
              LIMIT 1",
        )
        .bind(&scene.fleet)
        .bind(&scene.turn_id)
        .bind(afd_turns::Producer::TimerFire.as_str())
        .fetch_optional(&mut *conn)
        .await
        .expect("follow-up turn query succeeds");
        if let Some(row) = row {
            let status: String = row.try_get("status").expect("status");
            if status == af_core::turn::status::PROCESSED {
                let id: Uuid7 = row.try_get("id").expect("turn id");
                let answer: String = row.try_get("answer").expect("answer");
                return (id, answer);
            }
        }
        tokio::time::sleep(POLL).await;
    }
    panic!("timer_fire follow-up turn did not settle processed within {DEADLINE:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_sleeping_turn_releases_runner_slot_until_fire() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    let home = tempfile::tempdir().expect("storage home");
    let shutdown = CancellationToken::new();
    let (model, transcript) = FakeModel::new(vec![
        vec![call(
            "sleep-1",
            "schedule",
            json!({
                "duration_seconds": 2,
                "prompt": SLEEP_PROMPT,
            }),
        )],
        vec![say(WAKE_ANSWER)],
    ]);

    let runner = spawn_api_runner(&scene, home.path(), model, shutdown.clone());

    wait_turn_status(&scene, &scene.turn_id, af_core::turn::status::SLEEPING).await;
    assert_eq!(
        active_runs_for_fleet(&scene).await,
        0,
        "sleeping turn must release its runner slot immediately before the timer fires"
    );
    let (timer_type, fired, cancelled, fired_count) = timer_state(&scene).await;
    assert_eq!(timer_type, "one_shot");
    assert!(!fired, "timer must still be pending while slot is idle");
    assert!(!cancelled, "timer must not be cancelled");
    assert_eq!(fired_count, 0);

    let (wake_turn_id, answer) = wait_follow_up_turn(&scene).await;
    assert_ne!(wake_turn_id, scene.turn_id);
    assert_eq!(answer, WAKE_ANSWER);
    let (_, fired_after, cancelled_after, fired_count_after) = timer_state(&scene).await;
    assert!(fired_after, "dispatcher must stamp fired_at");
    assert!(!cancelled_after, "fired timer must not be cancelled");
    assert_eq!(fired_count_after, 1);

    let asked = transcript.asked();
    assert_eq!(
        asked.len(),
        2,
        "sleep must yield without an extra model step; wake launches turn 2"
    );
    assert!(
        asked[1].user.iter().any(|msg| msg.contains(SLEEP_PROMPT)),
        "wake turn must carry the armed timer prompt: {:?}",
        asked[1].user
    );

    shutdown.cancel();
    runner
        .await
        .expect("runner task joins")
        .expect("runner shuts down cleanly");
    supervisor.shutdown().await;
    scene.cleanup().await;
}
