//! Shared harness and database seeding for KVM durable-task concurrency and
//! task-row failover suites.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport,
};
use af_wire::policy::ExecutionPolicy;
use afr_agent::{
    AgentEngine, AgentRun, Completed, ExecutionResult, Needs, ResultOutcome, RunOutput,
};
use afr_engine::{Engine, HostProbe};
use afr_guest_client::Spawn;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::e2e::Scenario;
use crate::e2e_runner_tasks::seed_ready_task_on;

pub(super) const STATUS_ANSWER: &str = "status: lint-fixer and test-fixer are live";

/// Deterministic engine driving real Firecracker sandboxes for concurrent task
/// and chat runs.
#[derive(Debug)]
pub(super) struct TaskHarness {
    pub(super) tasks_live: Arc<AtomicUsize>,
    pub(super) task_entered: Arc<Notify>,
    pub(super) release_tasks: CancellationToken,
    pub(super) seen_task_titles: Arc<Mutex<Vec<String>>>,
}

impl TaskHarness {
    pub(super) fn holding() -> Self {
        Self {
            tasks_live: Arc::new(AtomicUsize::new(0)),
            task_entered: Arc::new(Notify::new()),
            release_tasks: CancellationToken::new(),
            seen_task_titles: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait::async_trait]
impl AgentEngine for TaskHarness {
    async fn prepare_durable_task(
        &self,
        _run: &af_wire::run::RunPayload<'_>,
        _verbs: &dyn afr_tools::RunVerbs,
    ) -> afr_agent::Result<Option<afr_agent::PreparedDurableTask>> {
        Ok(None)
    }

    fn admit(&self, _policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        Ok(Needs { sandbox: true })
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        if let Ok(agent) = run.agent.get().await {
            let spawn = Spawn::program("echo").arg("kvm-alive");
            if let Ok(child) = agent.spawn(&spawn).await {
                let _ending = child.ended(|_stream, _data| ()).await;
            }
        }
        if let Some(task) = run.run.durable_task.as_ref() {
            self.tasks_live.fetch_add(1, Ordering::SeqCst);
            self.task_entered.notify_waiters();
            tokio::select! {
                () = self.release_tasks.cancelled() => {}
                () = run.stop.cancelled() => {}
            }
            let report = DurableTaskReport {
                durable_task: DecisionDurableTaskVersion {
                    durable_task_id: task.durable_task_id.clone().into_owned(),
                    generation: task.generation,
                },
                disposition: DurableTaskDisposition::Blocked,
                decision_call_id: None,
                checkpoint_id: None,
                covered_input_sequence: task.covered_input_sequence,
                effect_watermark: task.confirmed_effect_watermark,
            };
            return Ok(finished(Some(report), "task paused cleanly"));
        }
        let titles: Vec<String> = run
            .run
            .unfinished_tasks
            .iter()
            .map(|record| record.title.clone())
            .collect();
        *self.seen_task_titles.lock().expect("title lock") = titles;
        Ok(finished(None, STATUS_ANSWER))
    }
}

fn finished(task: Option<DurableTaskReport>, content: &'static str) -> RunOutput {
    RunOutput {
        recovery: None,
        task,
        result: ExecutionResult {
            outcome: ResultOutcome::Completed(Completed),
            content: Cow::Borrowed(content),
            token_count: 0,
            wall_seconds: 1,
            input_tokens: 0,
            cached_input_tokens: 0,
            output_tokens: 0,
        },
        memory: Vec::new(),
        trace: None,
        records: Vec::new(),
        folded_through_sequence: None,
    }
}

/// The stored target of a task that edits no repository.
const API_ONLY: &str = r#"{"kind":"api_only"}"#;

pub(super) async fn seed_ready_task(scene: &Scenario, title: &str) -> Uuid7 {
    seed_ready_task_on(scene, title, API_ONLY, "run task").await
}

/// A runner's supervisor against the scenario's daemon, fetching a task's
/// repository from `fetch_from` (a `file://` URL ending in `/`) when one is given.
#[expect(
    clippy::too_many_arguments,
    reason = "a supervisor's boot: its daemon, host, engine, agent, origin and stop"
)]
pub(super) fn spawn_supervisor(
    scene: &Scenario,
    token: &str,
    home: &Path,
    engine: Box<dyn Engine>,
    agent: Box<dyn AgentEngine>,
    probe: HostProbe,
    fetch_from: Option<String>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<afr_supervisor::Result<()>> {
    use afr_supervisor::config::{
        ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
    };
    let home_str = home.to_string_lossy().into_owned();
    let origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let root = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_STREAM_URL, origin.as_str()),
        (ENV_STREAM_CA, root.as_str()),
        (ENV_RUNNER_TOKEN, token),
        (ENV_STORAGE_HOME, home_str.as_str()),
    ]);
    let (config, storage) = afr_supervisor::boot(&env).expect("valid runner config");
    tokio::spawn(async move {
        match fetch_from {
            Some(origin) => {
                afr_supervisor::run_fetching_from(
                    &config, storage, engine, agent, probe, &origin, shutdown,
                )
                .await
            }
            None => afr_supervisor::run(&config, storage, engine, agent, probe, shutdown).await,
        }
    })
}
