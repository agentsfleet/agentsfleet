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
use af_crypto::entropy::Entropy;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport,
};
use af_wire::policy::ExecutionPolicy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, SandboxTier};
use afd_db::test_util::mint_id;
use afr_agent::{
    AgentEngine, AgentRun, Completed, ExecutionResult, Needs, ResultOutcome, RunOutput,
};
use afr_engine::{Engine, HostProbe};
use afr_guest_client::Spawn;
use serde_json::json;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::e2e::Scenario;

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

pub(super) async fn settle_initial_turn(scene: &Scenario) {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    sqlx::query(
        "WITH moved AS (DELETE FROM exec.inbox WHERE id = $1 RETURNING *) \
         INSERT INTO exec.messages \
           (id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, lane_id, fleet_id, workspace_id, kind, actor, 'processed', \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                now(), interpreted_at, now(), durable_task_id, durable_task_generation, \
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL), \
                created_at FROM moved",
    )
    .bind(&scene.turn_id)
    .execute(&mut *conn)
    .await
    .expect("settle initial turn");
}

pub(super) async fn configure_runner(
    scene: &Scenario,
    runner_id: &Uuid7,
    workers: u32,
    decision_model_id: Option<&Uuid7>,
) {
    let policy = AssignedPolicy {
        durable_tasks_enabled: true,
        decision_model_id: decision_model_id.map(|id| Cow::Borrowed(id.as_str())),
        sandbox_tier: SandboxTier::Firecracker,
        network_policy: NetworkPolicy::AllowAll,
        registry_allowlist: Vec::new(),
        worker_count: workers,
    };
    afd_runner::Runners::new(scene.booted.database.clone(), Entropy::new())
        .platform()
        .edit(
            runner_id,
            afd_runner::RunnerEdit {
                assigned_policy: Some(&policy),
                labels: None,
            },
            af_core::clock::now(),
        )
        .await
        .expect("configure runner policy");
}

/// The stored target of a task that edits no repository.
const API_ONLY: &str = r#"{"kind":"api_only"}"#;

pub(super) async fn seed_ready_task(scene: &Scenario, title: &str) -> Uuid7 {
    seed_ready_task_on(scene, title, API_ONLY).await
}

/// [`seed_ready_task`], its stored `target` the JSON `target`.
pub(super) async fn seed_ready_task_on(scene: &Scenario, title: &str, target: &str) -> Uuid7 {
    let (durable_task_id, item_id, turn_id) = (mint_id(), mint_id(), mint_id());
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin tx");
    insert_task_rows(&mut tx, scene, &durable_task_id, &item_id, (title, target)).await;
    insert_continuation(&mut tx, scene, &turn_id, &durable_task_id, title).await;
    tx.commit().await.expect("commit seeded task");
    afd_bus::wake::publish(&scene.booted.bus, scene.fleet.clone()).await;
    durable_task_id
}

async fn insert_task_rows(
    tx: &mut sqlx::PgConnection,
    scene: &Scenario,
    durable_task_id: &Uuid7,
    item_id: &Uuid7,
    (title, target): (&str, &str),
) {
    sqlx::query(
        "INSERT INTO fleet.durable_task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())",
    )
    .bind(item_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.turn_id)
    .bind(durable_task_id)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO exec.lanes \
         (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status, \
          fencing_token, run_expires_at, ready_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, $2, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(durable_task_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.tenant)
    .execute(&mut *tx)
    .await
    .expect("seed durable task lane");
    sqlx::query(
        "INSERT INTO fleet.durable_tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, title, \
          objective, questions, goal_digest, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, effect_cursor, \
          confirmed_effect_watermark, max_model_nanos, used_model_nanos, max_running_nanos, \
          used_running_nanos, max_runs, used_runs, max_publications, used_publications, \
          max_decision_calls, used_decision_calls, expires_at, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'run task', '[]'::jsonb, repeat('b', 64), \
                 $7::jsonb, 'ready', 1, 1, 0, 0, 0, 0, 0, \
                 100000000000, 0, 600000000000, 0, 10, 0, 10, 0, 10, 0, \
                 now() + interval '1 hour', now(), now())",
    )
    .bind(durable_task_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&scene.tenant)
    .bind(item_id)
    .bind(title)
    .bind(target)
    .execute(&mut *tx)
    .await
    .expect("seed durable task");
}

async fn insert_continuation(
    tx: &mut sqlx::PgConnection,
    scene: &Scenario,
    turn_id: &Uuid7,
    durable_task_id: &Uuid7,
    title: &str,
) {
    let key = format!("{durable_task_id}:1");
    let body = json!({
        "message": format!("work on {title}"),
        "kind": "durable_task_continuation",
        "durable_task_id": durable_task_id,
        "generation": 1,
    })
    .to_string();
    sqlx::query(
        "INSERT INTO exec.inbox \
         (id, lane_id, fleet_id, workspace_id, producer, producer_key, payload_digest, actor, kind, \
          status, request_json, durable_task_id, durable_task_generation, created_at, updated_at) \
         VALUES ($1, $7, $2, $3, $8, $4, repeat('c', 64), $5, 'chat', \
                 'queued', $6::jsonb, $7, 1, now(), now())",
    )
    .bind(turn_id)
    .bind(&scene.fleet)
    .bind(&scene.workspace)
    .bind(&key)
    .bind(format!("durable_task:{durable_task_id}"))
    .bind(&body)
    .bind(durable_task_id)
    .bind(afd_turns::Producer::DurableTaskContinuation.as_str())
    .execute(&mut *tx)
    .await
    .expect("seed continuation turn");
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
