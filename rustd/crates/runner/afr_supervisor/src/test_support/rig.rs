//! A lessee over the fakes, for every suite that runs a run.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use af_egress::Resolve;
use af_wire::run::RunPayload;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, SandboxTier};
use afr_agent::AgentEngine;
use afr_engine::Limits;
use afr_guest_client::Unavailable;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    Answer, Calls, FakeAgent, FakeEngine, FakeResolver, GRANTED_UNTIL, INTERVAL_MS, bounded, clock,
    drain, plane,
};
use crate::client::{Call, Verb};
use crate::egress::Egress;
use crate::halt::Halt;
use crate::identity::Whoami;
use crate::parks::Parks;
use crate::run_loop::Lessee;
use crate::storage_home::StorageHome;
use crate::test_util::Healthy;
use crate::turns::FleetTurns;
use crate::workspace_clone::Mirrors;

/// Where a rig's repositories are served from, under its root, so no run
/// test ever reaches the network.
const ORIGINS: &str = "origins";

/// A lessee, its storage, the daemon's call log, and the fakes' counters.
pub(crate) struct Rig {
    root: tempfile::TempDir,
    pub(crate) home: StorageHome,
    pub(crate) lessee: Arc<Lessee>,
    pub(crate) calls: Calls,
    pub(crate) shutdown: CancellationToken,
    pub(crate) runs: Arc<AtomicUsize>,
    pub(crate) peak: Arc<AtomicUsize>,
    pub(crate) prepared: Arc<AtomicUsize>,
    pub(crate) destroyed: Arc<AtomicUsize>,
    /// What each fake run's sandbox source lent it, read by [`Rig::lent`];
    /// empty for an engine that is not the fake agent.
    lent: mpsc::UnboundedReceiver<Option<Unavailable>>,
    /// Drives host heartbeats for active runs inside the test rig.
    #[expect(dead_code, reason = "aborts rig heartbeat loop on drop")]
    heartbeat: tokio_util::task::AbortOnDropHandle<()>,
}

impl Rig {
    /// A lessee whose daemon answers with `answer`.
    pub(crate) fn new(
        answer: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        engine: FakeEngine,
        agent: FakeAgent,
    ) -> Self {
        Self::with_parks(answer, engine, agent, Parks::start(clock()))
    }

    /// [`Rig::new`], keeping its sandboxes in `parks`.
    pub(crate) fn with_parks(
        answer: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        engine: FakeEngine,
        agent: FakeAgent,
        parks: Parks,
    ) -> Self {
        Self::build(answer, engine, agent, parks, FakeResolver::default())
    }

    /// [`Rig::new`], resolving each run's egress through `resolver`.
    pub(crate) fn resolving(
        answer: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        engine: FakeEngine,
        agent: FakeAgent,
        resolver: impl Resolve + 'static,
    ) -> Self {
        Self::build(answer, engine, agent, Parks::start(clock()), resolver)
    }

    /// [`Rig::new`], running each turn on `agent`, such as the scripted
    /// engine; the run counters stay at zero.
    pub(crate) fn running(
        answer: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        engine: FakeEngine,
        agent: impl AgentEngine + 'static,
    ) -> Self {
        let runs = Arc::default();
        let peak = Arc::default();
        Self::assemble(
            answer,
            engine,
            (Box::new(agent), runs, peak),
            Parks::start(clock()),
            FakeResolver::default(),
        )
    }

    fn build(
        answer: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        engine: FakeEngine,
        mut agent: FakeAgent,
        parks: Parks,
        resolver: impl Resolve + 'static,
    ) -> Self {
        let runs = Arc::clone(&agent.runs);
        let peak = Arc::clone(&agent.peak);
        let (lending, lent) = mpsc::unbounded_channel();
        agent.lent = Some(lending);
        let mut rig = Self::assemble(
            answer,
            engine,
            (Box::new(agent), runs, peak),
            parks,
            resolver,
        );
        rig.lent = lent;
        rig
    }

    fn assemble(
        answer: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        engine: FakeEngine,
        (agent, runs, peak): (Box<dyn AgentEngine>, Arc<AtomicUsize>, Arc<AtomicUsize>),
        parks: Parks,
        resolver: impl Resolve + 'static,
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = StorageHome::open(root.path()).unwrap();
        let (plane, calls) = plane(answer);
        let shutdown = CancellationToken::new();
        let counters = (
            runs,
            peak,
            Arc::clone(&engine.prepared),
            Arc::clone(&engine.destroyed),
        );
        let lessee = Arc::new(Lessee {
            plane,
            engine: Box::new(engine),
            resolver: Box::new(resolver),
            agent,
            mirrors: Mirrors::new(
                home.mirrors(),
                format!("file://{}/", root.path().join(ORIGINS).display()),
            ),
            deliveries: tokio::sync::Notify::new(),
            staging: home.staging(),
            limits: Limits::default(),
            park_resume_timeout: crate::config::PARK_RESUME_TIMEOUT,
            parks,
            clock: clock(),
            halt: Halt::new(shutdown.clone()),
            whoami: Whoami::default(),
            recovery: crate::recovery::RecoveryResources::new().unwrap(),
        });
        let heartbeat = spawn_rig_heartbeat(lessee.plane.stream.clone(), shutdown.clone());
        let (runs, peak, prepared, destroyed) = counters;
        // No agent lends through this one: its sender is gone, so it reads
        // back empty.
        let (_unlent, lent) = mpsc::unbounded_channel();
        Self {
            root,
            home,
            lessee,
            calls,
            shutdown,
            runs,
            peak,
            prepared,
            destroyed,
            lent,
            heartbeat,
        }
    }

    /// Runs one run under a fresh turn coordinator, reaching nothing.
    pub(crate) async fn run(&self, run: &RunPayload<'_>) -> crate::Result<()> {
        self.run_under(run, &Egress::closed()).await
    }

    /// Runs one run under a fresh turn coordinator, reaching what `egress`
    /// admits.
    pub(crate) async fn run_under(
        &self,
        run: &RunPayload<'_>,
        egress: &Egress,
    ) -> crate::Result<()> {
        let (turns, coordinator) = FleetTurns::start();
        tokio::spawn(coordinator);
        bounded(
            "Rig::run_under / lessee.run",
            self.lessee
                .run(&turns, run, egress, CancellationToken::new()),
        )
        .await
    }

    /// Where the repository `owner/name` is served from: `<origins>/owner/name.git`.
    pub(crate) fn origins(&self) -> PathBuf {
        self.root.path().join(ORIGINS)
    }

    /// Every call the daemon received since the last look.
    pub(crate) fn calls(&mut self) -> Vec<Call> {
        drain(&mut self.calls)
    }

    /// What each fake run's sandbox source lent it since the last look.
    pub(crate) fn lent(&mut self) -> Vec<Option<Unavailable>> {
        std::iter::from_fn(|| self.lent.try_recv().ok()).collect()
    }
}

/// A daemon that answers every verb the way a healthy one would; `special`
/// answers first when it has an answer.
pub(crate) fn daemon(
    special: impl Fn(&Call) -> Option<Answer> + Send + Sync + 'static,
) -> impl Fn(&Call) -> Answer + Send + Sync + 'static {
    let healthy = Healthy {
        assigned: AssignedPolicy {
            durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
            decision_model_id: None,
            sandbox_tier: SandboxTier::Firecracker,
            network_policy: NetworkPolicy::AllowAll,
            registry_allowlist: Vec::new(),
            worker_count: 1,
        },
        interval_ms: INTERVAL_MS,
        granted_until: GRANTED_UNTIL,
    };
    let replies: std::collections::HashMap<_, _> = [
        Verb::Heartbeat,
        Verb::Renew,
        Verb::Load,
        Verb::Capture,
        Verb::Recall,
        Verb::Items,
        Verb::Artifacts,
        Verb::Me,
        Verb::Progress,
        Verb::Report,
        Verb::Folds,
        Verb::TurnCheckpoint,
        Verb::ContextLoad,
    ]
    .into_iter()
    .map(|verb| {
        let body = serde_json::to_vec(&healthy.to(Some(verb))).unwrap();
        (verb, bytes::Bytes::from(body))
    })
    .collect();
    move |call| {
        special(call).unwrap_or_else(|| {
            if call.verb == Verb::Report {
                return acknowledge_report(call);
            }
            // A healthy daemon releases a restore's reader pin with no body.
            if call.verb == Verb::DurableTaskCheckpointPinRelease {
                return Answer::Reply(bytes::Bytes::new());
            }
            let body = replies.get(&call.verb).unwrap_or_else(|| {
                panic!(
                    "unexpected fake daemon request: {} {}",
                    call.verb, call.path
                )
            });
            Answer::Reply(body.clone())
        })
    }
}

fn acknowledge_report(call: &Call) -> Answer {
    let request: af_wire::report::ReportRequest<'_> =
        serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
    Answer::Reply(
        serde_json::to_vec(&af_wire::report::ReportResponse {
            ok: true,
            park: request
                .parked_until
                .map(|expires_at| af_wire::report::AcceptedPark {
                    run_id: request.run_id.to_string(),
                    fencing_token: request.fencing_token,
                    expires_at,
                }),
        })
        .unwrap()
        .into(),
    )
}

/// The body of the last report the daemon received.
pub(crate) fn reported(calls: &[Call]) -> serde_json::Value {
    calls
        .iter()
        .rfind(|call| call.verb == Verb::Report)
        .and_then(|report| report.body.as_ref())
        .and_then(|body| serde_json::from_slice(body).ok())
        .unwrap_or_default()
}

/// Where the first call of `verb` falls among `calls`.
pub(crate) fn position(calls: &[Call], verb: Verb) -> Option<usize> {
    calls.iter().position(|call| call.verb == verb)
}

fn spawn_rig_heartbeat(
    stream: crate::uplink::StreamHandle,
    shutdown: CancellationToken,
) -> tokio_util::task::AbortOnDropHandle<()> {
    tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        let request = af_wire::runner::HeartbeatRequest {
            capability_report: None,
            selftest: None,
            parked: af_wire::runner::ParkedFleets::default(),
            closing: false,
            host: af_wire::runner::HostFacts::default(),
        };
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = stream.renewing.beats().notified() => {}
            }
            let active = stream.renewing.active_ids();
            if active.is_empty() {
                continue;
            }
            match stream.heartbeat(&request).await {
                Ok(ack) => {
                    stream
                        .renewing
                        .extend_host_heartbeat(ack.heartbeat_expires_at);
                    for id in &ack.cancel_attempts {
                        stream.renewing.refuse(id, af_core::error_code::RUN_LOST);
                    }
                }
                Err(failure) if !failure.is_retryable() => {
                    let code = failure.refusal_code().unwrap_or_else(|| failure.code());
                    for id in &active {
                        stream.renewing.refuse(id, code);
                    }
                }
                Err(_) => {}
            }
        }
    }))
}
