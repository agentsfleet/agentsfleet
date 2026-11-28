//! A run, end to end, through the Rust runner against the daemon that ships.
//!
//! Marked `#[ignore]` like the rest of the live-service suite. It starts a
//! runner, which builds its sandboxes in Firecracker microVMs, so it runs on
//! a KVM host: the CI kernel job (`make test-integration-kvm`).
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_state::sql::{RUN_STATUS_ACTIVE, RUN_STATUS_REPORTED};
use afr_engine_firecracker::test_util::KvmHost;
use agentsfleetd::supervisor::Supervisor;

use crate::e2e::scenario;

#[path = "integration_rust_runner_overlap.rs"]
mod overlap;
#[path = "integration_rust_runner_tenant.rs"]
mod tenant;

/// How long the runner is given to take, run and settle the seeded event.
const SETTLE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

/// How often the run row is read while waiting for it to settle.
const SETTLE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// The newest run the fleet was issued, by status.
const LATEST_RUN_STATUS: &str =
    "SELECT status FROM thread.runs WHERE fleet_id = $1 ORDER BY created_at DESC LIMIT 1";

/// The content one fleet memory key holds.
const REMEMBERED_CONTENT: &str =
    "SELECT content FROM memory.entries WHERE fleet_id = $1 AND key = $2";

/// The memory item the scripted run remembers and the push must carry.
const REMEMBERED_KEY: &str = "rust-runner-roundtrip";

/// The tool the scripted run calls.
const TOOL: &str = "shell";

/// What the scripted run says, streamed as its answer.
const ANSWER: &str = "the scripted scene is done";

/// A run, end to end, through the Rust runner: it heartbeats, takes the
/// seeded event, runs a scripted turn whose tool call executes through the
/// guest agent, streams its frames to the fleet's live tail, pushes memory,
/// settles the report, and leaves no sandbox behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs live Postgres and NATS and a KVM host: make test-integration-kvm"]
async fn test_rust_runner_run_roundtrip() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    allow_all_egress(&scene).await;
    let mut tail = crate::tail::tail_of(&scene.fleet).await;
    crate::tail::settle().await;
    let home = tempfile::tempdir().expect("a storage home");
    let shutdown = tokio_util::sync::CancellationToken::new();
    let KvmHost {
        engine,
        probe,
        lease,
    } = crate::kvm_host::boot();
    let runner = tokio::spawn(rust_runner(
        &scene,
        &scene.token,
        home.path(),
        (Box::new(engine), Box::new(scripted()), probe),
        shutdown.clone(),
    ));

    assert_settled(&scene).await;
    assert_frames(&mut tail).await;
    assert_memory_pushed(&scene).await;

    shutdown.cancel();
    runner
        .await
        .expect("the runner task joins")
        .expect("the runner stops cleanly on shutdown");
    assert_eq!(
        lease.left(),
        Vec::<std::path::PathBuf>::new(),
        "no sandbox outlives its run"
    );
    assert_eq!(
        lease.monitors(),
        Vec::<u32>::new(),
        "no microVM outlives its run"
    );
    lease.close().expect("the toolbox unmounts");
    drop(tail);
    supervisor.shutdown().await;
    // Retired like every other scenario's fleet: left `active` with its run,
    // the next daemon's expiry sweeper re-marks it and the scenarios after
    // this one spend their poll budget on it (`e2e_retire`).
    scene.cleanup().await;
}

/// The run is reported, and the event carries the scripted turn's outcome
/// and answer — not merely a run that left `held`.
async fn assert_settled(scene: &crate::e2e::Scenario) {
    assert_eq!(
        settled_status(scene).await.as_deref(),
        Some(RUN_STATUS_REPORTED)
    );
    let status = crate::reads::event_column(scene, &scene.turn_id, "status").await;
    assert_eq!(status.as_deref(), Some("processed"));
    let answer = crate::reads::event_column(scene, &scene.turn_id, "answer_text").await;
    assert_eq!(answer.as_deref(), Some(ANSWER));
}

/// Both tool-call frames and the answer chunk reached the fleet's live tail.
async fn assert_frames(tail: &mut crate::tail::Tail) {
    let kinds = frame_kinds(tail).await;
    for kind in ["tool_call_started", "tool_call_completed", "chunk"] {
        assert!(
            kinds.iter().any(|seen| seen == kind),
            "{kind} reached the tail: {kinds:?}"
        );
    }
}

/// The remembered item is in the fleet's durable memory, read from the store:
/// the runner's own memory read is scoped to a live run, and this one is
/// settled.
async fn assert_memory_pushed(scene: &crate::e2e::Scenario) {
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    let content: Option<String> = sqlx::query_scalar(REMEMBERED_CONTENT)
        .bind(&scene.fleet)
        .bind(REMEMBERED_KEY)
        .fetch_optional(&mut *connection)
        .await
        .expect("the memory table reads");
    assert_eq!(
        content.as_deref(),
        Some(ANSWER),
        "the remembered item was pushed"
    );
}

/// Reassigns the seeded runner `firecracker` with no egress control, so the
/// run's tools reach what they name.
pub(crate) async fn allow_all_egress(scene: &crate::e2e::Scenario) {
    use af_wire::runner::{AssignedPolicy, NetworkPolicy, SandboxTier};
    let policy = AssignedPolicy {
        durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
        decision_model_id: None,
        sandbox_tier: SandboxTier::Firecracker,
        network_policy: NetworkPolicy::AllowAll,
        registry_allowlist: Vec::new(),
        worker_count: 1,
        extra_binds: Vec::new(),
    };
    afd_runner::Runners::new(
        scene.booted.database.clone(),
        af_crypto::entropy::Entropy::new(),
    )
    .platform()
    .edit(
        &scene.runner_id,
        afd_runner::RunnerEdit {
            assigned_policy: Some(&policy),
            labels: None,
        },
        af_core::clock::now(),
    )
    .await
    .expect("an operator may relax a runner's egress");
}

/// What a runner builds sandboxes with, what runs its turns, and what its
/// host's boot measured.
type Engines = (
    Box<dyn afr_engine::Engine>,
    Box<dyn afr_agent::AgentEngine>,
    afr_engine::HostProbe,
);

/// The Rust runner's supervisor, pointed at the scenario's daemon as the runner
/// `token` names, building with `engine` and running each turn on `agent`.
fn rust_runner(
    scene: &crate::e2e::Scenario,
    token: &str,
    home: &std::path::Path,
    (engine, agent, probe): Engines,
    shutdown: tokio_util::sync::CancellationToken,
) -> impl Future<Output = afr_supervisor::Result<()>> + use<> {
    use afr_supervisor::config::{ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME};
    let home = home.to_string_lossy().into_owned();
    let origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let root = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (afr_supervisor::config::ENV_STREAM_URL, origin.as_str()),
        (afr_supervisor::config::ENV_STREAM_CA, root.as_str()),
        (ENV_RUNNER_TOKEN, token),
        (ENV_STORAGE_HOME, home.as_str()),
    ]);
    let (config, home) = afr_supervisor::boot(&env).expect("the scenario's env is valid");
    async move { afr_supervisor::run(&config, home, engine, agent, probe, shutdown).await }
}

/// A turn that runs one process, says one thing and remembers one item.
fn scripted() -> afr_agent::scripted::ScriptedEngine {
    use afr_agent::scripted::{ScriptedEngine, Step};
    use std::borrow::Cow;
    ScriptedEngine::new([
        Step::Run {
            tool: TOOL,
            spawn: afr_guest_client::Spawn::program("echo").arg("hi"),
        },
        Step::Say(ANSWER.to_owned()),
        Step::Remember(af_wire::memory::MemoryDelta {
            key: Cow::Borrowed(REMEMBERED_KEY),
            content: Cow::Borrowed(ANSWER),
            category: Cow::Borrowed("core"),
            visibility: af_wire::memory::Visibility::Fleet,
        }),
    ])
}

/// The fleet's run status once it leaves `active`, or `None` past the deadline.
///
/// A run is born `active`, so a poll that stopped at the first row it saw
/// passed only when the whole run fit between two reads.
async fn settled_status(scene: &crate::e2e::Scenario) -> Option<String> {
    let deadline = tokio::time::Instant::now() + SETTLE_DEADLINE;
    while tokio::time::Instant::now() < deadline {
        let mut connection = scene
            .booted
            .database
            .acquire()
            .await
            .expect("a pooled connection");
        let status: Option<String> = sqlx::query_scalar(LATEST_RUN_STATUS)
            .bind(&scene.fleet)
            .fetch_optional(&mut *connection)
            .await
            .expect("the run table reads");
        if status
            .as_deref()
            .is_some_and(|status| status != RUN_STATUS_ACTIVE)
        {
            return status;
        }
        tokio::time::sleep(SETTLE_POLL).await;
    }
    None
}

/// Every frame kind the tail carried, read until it falls quiet.
async fn frame_kinds(tail: &mut crate::tail::Tail) -> Vec<String> {
    let mut kinds = Vec::new();
    while let Some(frame) = crate::tail::next_frame(tail).await {
        if let Some(kind) = frame.get("kind").and_then(serde_json::Value::as_str) {
            kinds.push(kind.to_owned());
        }
    }
    kinds
}
