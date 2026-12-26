//! Runner supervisor harness and scripted model helpers for the packed CAS
//! streaming-restore end-to-end suite.
#![expect(
    clippy::expect_used,
    reason = "test harness: broken runner boot must fail loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskContext, DurableTaskDisposition, DurableTaskReport,
};
use af_wire::policy::ExecutionPolicy;
use afr_agent::{AgentEngine, AgentRun, Completed, Failure, Needs, ResultOutcome, RunOutput};
use afr_engine::{HostProbe, REQUIRED_CONTROLLERS};
use afr_supervisor::config::{
    ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
};
use afr_tools::catalog::{FILE_READ, FILE_WRITE};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::guest_engine::EmptyGuestEngine;
use super::repo::PrRepo;
use super::s3_server::S3Server;
use super::{
    ALPHA_CONTENT, ALPHA_PATH, BETA_CONTENT, BETA_PATH, CACHE_CONTENT, CACHE_PATH, GAMMA_CONTENT,
    GAMMA_PATH, PROPOSE_CHANGE,
};
use crate::e2e::Scenario;
use crate::fake_model::{FakeModel, Transcript, call, say};

#[derive(Debug)]
pub(super) struct ObservingLoop(afr_agent::Loop);

impl ObservingLoop {
    pub(super) fn over(model: FakeModel) -> Self {
        let network = af_egress::Network::new().expect("runner egress client");
        Self(afr_agent::Loop::new(
            afr_tools::Catalog::hosted(Arc::new(network)),
            model,
        ))
    }
}

#[async_trait::async_trait]
impl AgentEngine for ObservingLoop {
    async fn prepare_durable_task(
        &self,
        run: &af_wire::run::RunPayload<'_>,
        verbs: &dyn afr_tools::RunVerbs,
    ) -> afr_agent::Result<Option<afr_agent::PreparedDurableTask>> {
        self.0.prepare_durable_task(run, verbs).await
    }

    fn admit(&self, policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        self.0.admit(policy)
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        let mut output = self.0.run(run).await?;
        let stopped = matches!(
            &output.result.outcome,
            ResultOutcome::Failed(Failure { class: None, .. })
        );
        let report = output
            .recovery
            .as_ref()
            .filter(|_| stopped && output.task.is_none())
            .map(|recovery| blocked_report(&recovery.task));
        if report.is_some() {
            output.task = report;
            output.result.outcome = ResultOutcome::Completed(Completed);
            output.result.content = afr_agent::testing::GOAL_BLOCKED.into();
        }
        Ok(output)
    }
}

fn blocked_report(task: &DurableTaskContext<'_>) -> DurableTaskReport {
    DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: task.durable_task_id.clone().into_owned(),
            generation: task.generation,
        },
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: task.covered_input_sequence,
        effect_watermark: task.confirmed_effect_watermark,
    }
}

fn probe() -> HostProbe {
    HostProbe {
        cgroup_controllers: REQUIRED_CONTROLLERS.map(str::to_owned).to_vec(),
        kvm: af_wire::runner::Kvm::Usable,
        toolbox_filesystem: true,
        workspace_direct_io: None,
        egress: false,
    }
}

pub(super) struct RunningHost {
    handle: tokio::task::JoinHandle<afr_supervisor::Result<()>>,
    stop: CancellationToken,
    home: tempfile::TempDir,
}

impl RunningHost {
    pub(super) async fn stop(self) -> tempfile::TempDir {
        self.stop.cancel();
        self.handle
            .await
            .expect("runner joins")
            .expect("runner exits cleanly");
        self.home
    }
}

pub(super) fn start_runner(
    scene: &Scenario,
    token: &str,
    repo: &PrRepo,
    s3: &S3Server,
    agent: ObservingLoop,
) -> RunningHost {
    let home = tempfile::tempdir().expect("runner storage home");
    let home_str = home.path().to_string_lossy().into_owned();
    let stream_origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let ca_file = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_STREAM_URL, stream_origin.as_str()),
        (ENV_STREAM_CA, ca_file.as_str()),
        (ENV_RUNNER_TOKEN, token),
        (ENV_STORAGE_HOME, home_str.as_str()),
    ]);
    let (config, storage) = afr_supervisor::boot(&env).expect("valid runner config");
    let origin = repo.origin.clone();
    let transfer_client = s3.client();
    let stop = CancellationToken::new();
    let runner_stop = stop.clone();
    let handle = tokio::spawn(async move {
        afr_supervisor::run_fetching_with_transfers(
            &config,
            storage,
            Box::new(EmptyGuestEngine::new()),
            Box::new(agent),
            probe(),
            (&origin, transfer_client),
            runner_stop,
        )
        .await
    });
    RunningHost { handle, stop, home }
}

pub(super) fn writer_model() -> FakeModel {
    let acted = Arc::new(AtomicBool::new(false));
    FakeModel::deciding(move |asked| {
        if !asked.tools.iter().any(|tool| tool == PROPOSE_CHANGE) {
            return vec![say("noted")];
        }
        if acted.swap(true, Ordering::SeqCst) {
            return vec![say("files written")];
        }
        vec![
            call(
                "w-alpha",
                FILE_WRITE.name(),
                json!({"path": ALPHA_PATH, "content": ALPHA_CONTENT}),
            ),
            call(
                "w-beta",
                FILE_WRITE.name(),
                json!({"path": BETA_PATH, "content": BETA_CONTENT}),
            ),
            call(
                "w-gamma",
                FILE_WRITE.name(),
                json!({"path": GAMMA_PATH, "content": GAMMA_CONTENT}),
            ),
            call(
                "w-cache",
                FILE_WRITE.name(),
                json!({"path": CACHE_PATH, "content": CACHE_CONTENT}),
            ),
        ]
    })
    .0
}

pub(super) fn reader_model(paths: &'static [&'static str]) -> (FakeModel, Transcript) {
    let acted = Arc::new(AtomicBool::new(false));
    FakeModel::deciding(move |asked| {
        if !asked.tools.iter().any(|tool| tool == PROPOSE_CHANGE) {
            return vec![say("noted")];
        }
        if acted.swap(true, Ordering::SeqCst) {
            return vec![say("files read")];
        }
        paths
            .iter()
            .enumerate()
            .map(|(idx, path)| call(&format!("r-{idx}"), FILE_READ.name(), json!({"path": path})))
            .collect()
    })
}
