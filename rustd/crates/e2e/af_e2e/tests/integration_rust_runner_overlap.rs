//! A chat's first words reach the fleet's live tail while its sandbox is still
//! being built: through the daemon that ships, the runner's build runs beside
//! the turn's first model call, and the turn's tool call still runs in the
//! sandbox once it is ready.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use af_core::turn::status::PROCESSED;
use af_wire::tool_trace::ToolCallStatus;
use afd_state::sql::RUN_STATUS_REPORTED;
use afr_engine::{Capabilities, Engine, Granted, Limits, Sandbox, SandboxSpec, Sweep, Swept};
use afr_engine_firecracker::FirecrackerEngine;
use afr_engine_firecracker::test_util::KvmHost;
use agentsfleetd::supervisor::Supervisor;
use tokio::time::Instant;

use super::{ANSWER, SETTLE_DEADLINE, TOOL, allow_all_egress, rust_runner, settled_status};
use crate::e2e::scenario;

/// How long the stalled engine holds every prepare: long enough that a turn
/// waiting for its sandbox could not stream first by accident.
const PREPARE_TAKES: Duration = Duration::from_secs(2);
/// The frame kind the turn's answer streams as.
const CHUNK: &str = "chunk";
/// The frame kind a finished tool call streams as.
const TOOL_COMPLETED: &str = "tool_call_completed";

/// The Firecracker engine, answering each prepare only after
/// [`PREPARE_TAKES`] and noting when the first one was ready.
#[derive(Debug)]
struct Stalled {
    inner: FirecrackerEngine,
    ready: Arc<OnceLock<Instant>>,
}

impl Stalled {
    /// `inner`, noting in `ready` when its first sandbox was.
    fn new(inner: FirecrackerEngine, ready: &Arc<OnceLock<Instant>>) -> Self {
        Self {
            inner,
            ready: Arc::clone(ready),
        }
    }
}

#[async_trait::async_trait]
impl Engine for Stalled {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn grant(&self, limits: Limits) -> afr_engine::Result<Granted> {
        self.inner.grant(limits)
    }

    fn admission_bound(&self) -> Option<afr_engine::AdmissionBound> {
        self.inner.admission_bound()
    }

    async fn sweep(&self, scope: Sweep<'_>) -> afr_engine::Result<Swept> {
        self.inner.sweep(scope).await
    }

    async fn prepare(&self, spec: SandboxSpec<'_>) -> afr_engine::Result<Box<dyn Sandbox>> {
        tokio::time::sleep(PREPARE_TAKES).await;
        let prepared = self.inner.prepare(spec).await;
        if prepared.is_ok() {
            self.ready.get_or_init(Instant::now);
        }
        prepared
    }
}

/// A turn that answers first, then runs one process in its sandbox.
fn answering_first() -> afr_agent::scripted::ScriptedEngine {
    use afr_agent::scripted::{ScriptedEngine, Step};
    ScriptedEngine::new([
        Step::Say(ANSWER.to_owned()),
        Step::Run {
            tool: TOOL,
            spawn: afr_guest_client::Spawn::program("echo").arg("hi"),
        },
    ])
}

/// Every frame the tail carried after the first chunk, read until it falls
/// quiet or [`SETTLE_DEADLINE`] passes, whichever is first.
async fn later_frames(tail: &mut crate::tail::Tail) -> Vec<serde_json::Value> {
    let deadline = Instant::now() + SETTLE_DEADLINE;
    let mut frames = Vec::new();
    while Instant::now() < deadline {
        let Some(frame) = crate::tail::next_frame(tail).await else {
            break;
        };
        frames.push(frame);
    }
    frames
}

/// The first chunk reached the tail before the sandbox the turn's tool call
/// built was ready.
fn assert_streamed_first(streamed: Instant, ready: &OnceLock<Instant>) {
    let ready = *ready.get().expect("the turn's tool call built a sandbox");
    assert!(
        streamed < ready,
        "the first chunk streamed {:?} after the sandbox was ready",
        streamed.saturating_duration_since(ready)
    );
}

/// The turn's tool call ran in the sandbox once it was ready, and succeeded.
fn assert_tool_succeeded(later: &[serde_json::Value]) {
    let completed = later
        .iter()
        .find(|frame| frame.get("kind").and_then(serde_json::Value::as_str) == Some(TOOL_COMPLETED))
        .and_then(|frame| frame.get("status").cloned());
    assert_eq!(
        completed,
        serde_json::to_value(ToolCallStatus::Succeeded).ok(),
        "the tool ran in the sandbox once it was ready: {later:?}"
    );
}

/// When the first answer chunk reached the tail, read while the runner runs.
async fn chunk_arrived(tail: &mut crate::tail::Tail) -> Option<Instant> {
    let deadline = Instant::now() + SETTLE_DEADLINE;
    while Instant::now() < deadline {
        let Some(frame) = crate::tail::next_frame(tail).await else {
            continue;
        };
        if frame.get("kind").and_then(serde_json::Value::as_str) == Some(CHUNK) {
            return Some(Instant::now());
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs live Postgres and NATS and a KVM host: make test-integration-kvm"]
async fn test_chat_streams_before_sandbox_ready() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    allow_all_egress(&scene).await;
    let mut tail = crate::tail::tail_of(&scene.fleet).await;
    crate::tail::settle().await;
    let home = tempfile::tempdir().expect("a storage home");
    let shutdown = tokio_util::sync::CancellationToken::new();
    let ready = Arc::default();
    let KvmHost {
        engine,
        probe,
        lease,
    } = crate::kvm_host::boot();
    let runner = tokio::spawn(rust_runner(
        &scene,
        &scene.token,
        home.path(),
        (
            Box::new(Stalled::new(engine, &ready)),
            Box::new(answering_first()),
            probe,
        ),
        shutdown.clone(),
    ));

    let streamed = chunk_arrived(&mut tail).await.expect("the answer streamed");
    let later = later_frames(&mut tail).await;
    assert_eq!(
        settled_status(&scene).await.as_deref(),
        Some(RUN_STATUS_REPORTED)
    );
    assert_streamed_first(streamed, &ready);
    assert_tool_succeeded(&later);
    let status = crate::reads::event_column(&scene, &scene.turn_id, "status").await;
    assert_eq!(status.as_deref(), Some(PROCESSED), "the turn was processed");

    shutdown.cancel();
    runner
        .await
        .expect("the runner task joins")
        .expect("the runner stops cleanly on shutdown");
    lease.close().expect("the toolbox unmounts");
    drop(tail);
    supervisor.shutdown().await;
    scene.cleanup().await;
}
