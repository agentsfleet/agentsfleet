//! The real runner executes one metered tool in its microVM; the guest's own
//! workspace synchronizes the test with that tool, and the host's view of the
//! microVM is its monitor process.
#![expect(clippy::expect_used, reason = "integration preconditions fail loudly")]

use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::timing::STREAM_ANSWER_TIMEOUT;
use af_wire::policy::ExecutionPolicy;
use afr_agent::scripted::{ScriptedEngine, Step};
use afr_agent::{AgentEngine, AgentRun, Needs, RunOutput};
use afr_engine_firecracker::test_util::{HostGuard, KvmHost};
use afr_guest_client::AgentSource;
use afr_tools::ENGINE_STOP_GRACE;
use guffbolt::Usage;
use tokio::sync::watch;
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

use crate::e2e::Scenario;
use crate::e2e_clock::RUN_TTL;

pub(super) const ANSWER: &str = "the interrupted native session recovered";
/// The workspace file the tool appends one line to each time it executes.
const EFFECT: &str = "effect";
/// The workspace file whose arrival lets the tool end.
const RELEASE: &str = "release";
/// Relative paths: the tool works in the workspace's top, which the guest
/// agent's file calls resolve a relative path against.
const SCRIPT: &str = "printf 'executed\\n' >> \"$1\"; while [ ! -f \"$2\" ]; do sleep 0.05; done";
/// The most of the effect file one read takes: far above the line or two a
/// run writes.
const EFFECT_READ_BYTES: u64 = 4096;
/// How often the guest's workspace is read while waiting on the tool.
const POLL: Duration = Duration::from_millis(10);

pub(super) struct Runner {
    observed: Arc<Observed>,
    _home: tempfile::TempDir,
    guard: HostGuard,
    stop: CancellationToken,
    task: AbortOnDropHandle<afr_supervisor::Result<()>>,
}

impl Runner {
    pub(super) async fn start(scene: &Scenario, origin: &str) -> Self {
        crate::test_integration_rust_runner::allow_all_egress(scene).await;
        let home = tempfile::tempdir().expect("runner storage home");
        let config = configuration(scene, origin, home.path());
        let (config, storage) = afr_supervisor::boot(&config).expect("runner configuration");
        let config = config.with_tuning(afr_supervisor::config::Tuning {
            shutdown_grace: RUN_TTL,
            ..afr_supervisor::config::Tuning::DEFAULT
        });
        let KvmHost {
            engine,
            probe,
            guard,
        } = crate::kvm_host::boot();
        let observed = Arc::new(Observed::default());
        let agent = Watched {
            script: script(),
            observed: Arc::clone(&observed),
        };
        let stop = CancellationToken::new();
        let shutdown = stop.clone();
        let task = tokio::spawn(async move {
            afr_supervisor::run(
                &config,
                storage,
                Box::new(engine),
                Box::new(agent),
                probe,
                shutdown,
            )
            .await
        });
        Self {
            observed,
            _home: home,
            guard,
            stop,
            task: AbortOnDropHandle::new(task),
        }
    }

    /// Waits until the tool runs in its microVM, and answers the process
    /// identifier of that microVM's monitor.
    pub(super) async fn started(&self) -> u32 {
        let mut started = self.observed.started.subscribe();
        tokio::time::timeout(
            STREAM_ANSWER_TIMEOUT * 4,
            started.wait_for(|started| *started),
        )
        .await
        .expect("the real tool process starts")
        .expect("the observer stays");
        let monitors = self.guard.monitors();
        assert_eq!(monitors.len(), 1, "one microVM runs the tool: {monitors:?}");
        monitors
            .into_iter()
            .next()
            .expect("the tool's microVM monitor")
    }

    pub(super) fn release(&self) {
        self.observed.release.cancel();
    }

    /// How many times the tool executed, as its lines in the guest's
    /// workspace counted them.
    pub(super) fn executions(&self) -> usize {
        self.observed.executions.load(Ordering::SeqCst)
    }

    pub(super) async fn stop(mut self) {
        self.stop.cancel();
        tokio::time::timeout(
            RUN_TTL + ENGINE_STOP_GRACE * 2 + STREAM_ANSWER_TIMEOUT,
            &mut self.task,
        )
        .await
        .expect("runner shutdown is bounded during a report outage")
        .expect("runner task joins")
        .expect("runner shutdown succeeds");
        assert_eq!(
            self.guard.left(),
            Vec::<std::path::PathBuf>::new(),
            "no sandbox outlives the runner"
        );
        assert_eq!(
            self.guard.monitors(),
            Vec::<u32>::new(),
            "no microVM outlives the runner"
        );
        self.guard.close().expect("the toolbox unmounts");
    }
}

/// What the test reads of the tool through the guest agent.
#[derive(Debug)]
struct Observed {
    /// The tool's lines, summed over every run that started it.
    executions: AtomicUsize,
    /// Set once a run's tool has written its line.
    started: watch::Sender<bool>,
    /// Cancelled when the test lets the tool end.
    release: CancellationToken,
}

impl Default for Observed {
    fn default() -> Self {
        Self {
            executions: AtomicUsize::new(0),
            started: watch::Sender::new(false),
            release: CancellationToken::new(),
        }
    }
}

impl Observed {
    /// Reads the tool's line from the run's workspace, through the run's own
    /// guest agent, then writes the release file there once the test lets
    /// it. Never ends: the run's end drops it.
    async fn watch(&self, source: &dyn AgentSource) -> Infallible {
        if let Ok(agent) = source.get().await {
            let lines = loop {
                if let Ok(effect) = agent.read_file(EFFECT, EFFECT_READ_BYTES).await {
                    let lines = String::from_utf8_lossy(&effect.data).lines().count();
                    if lines > 0 {
                        break lines;
                    }
                }
                tokio::time::sleep(POLL).await;
            };
            self.executions.fetch_add(lines, Ordering::SeqCst);
            self.started.send_replace(true);
            self.release.cancelled().await;
            while agent.write_file(RELEASE, Vec::new().into()).await.is_err() {
                tokio::time::sleep(POLL).await;
            }
        }
        std::future::pending().await
    }
}

/// The scripted turn, with its tool watched through the run's guest agent.
#[derive(Debug)]
struct Watched {
    script: ScriptedEngine,
    observed: Arc<Observed>,
}

#[async_trait::async_trait]
impl AgentEngine for Watched {
    fn admit(&self, policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        self.script.admit(policy)
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        let source = run.agent;
        tokio::select! {
            output = self.script.run(run) => output,
            never = self.observed.watch(source) => match never {},
        }
    }
}

fn configuration(scene: &Scenario, origin: &str, home: &Path) -> af_core::env::MapEnv {
    use afr_supervisor::config::{
        ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
    };
    let root = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_RUNNER_TOKEN, scene.token.as_str()),
        (ENV_STORAGE_HOME, home.to_string_lossy().as_ref()),
        (ENV_STREAM_URL, origin),
        (ENV_STREAM_CA, root.as_str()),
    ])
}

fn script() -> ScriptedEngine {
    ScriptedEngine::new([
        Step::Spend(Usage {
            input: 12000,
            cached_input: 0,
            cache_write: 0,
            cache_write_5m: 0,
            cache_write_1h: 0,
            output: 4000,
        }),
        Step::Run {
            tool: "shell",
            spawn: afr_guest_client::Spawn::program("sh")
                .arg("-c")
                .arg(SCRIPT)
                .arg("native-recovery")
                .arg(EFFECT)
                .arg(RELEASE),
        },
        Step::Say(ANSWER.to_owned()),
    ])
}
