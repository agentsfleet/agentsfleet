//! Construction groups retain each shared owner while the serving plane is assembled.

use super::PlaneParts;
use super::run_plane::{Sealing, durable_task_plane, run_plane};
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_observability::Analytics;
use afd_billing::biller::Biller;
use afd_credential::provider::Providers;
use afd_db::Db;
use afd_fleet::run::RunService;
use afd_runner::Runners;
use afd_turns::Turns;
use std::sync::Arc;

type StorageConfig =
    Option<garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>>;

pub(super) struct Common {
    pub(super) providers: Providers,
    pub(super) github_client: reqwest::Client,
    pub(super) turns: Turns,
    pub(super) biller: Arc<dyn Biller>,
    pub(super) creations: afd_fleet_lifecycle::Creations,
}

impl Common {
    pub(super) fn new(parts: &PlaneParts) -> Self {
        let providers = Providers::new(
            parts.database.clone(),
            Arc::clone(&parts.kek),
            Entropy::new(),
        );
        let github_client = parts.storage_client.clone();
        let tuning = &parts.runtime.operations.tuning;
        let turns = Turns::new(parts.database.clone(), parts.bus.clone(), Entropy::new())
            .with_budgets(afd_turns::budget::Budgets {
                deployment_backlog: tuning.turns.max_queued_turns,
            });
        let biller = crate::billing::biller(parts.database.clone());
        let creations = afd_fleet_lifecycle::Creations::new(
            parts.database.clone(),
            Entropy::new(),
            turns.clone(),
        )
        .with_list_page(pages(tuning.api).list)
        .with_system_workspace(parts.platform_admin_workspace.clone());
        Self {
            providers,
            github_client,
            turns,
            biller,
            creations,
        }
    }
}

pub(super) struct NativeInputs<'a> {
    pub(super) mcp: afd_app::mcp::McpServers,
    pub(super) runtime: crate::preflight::RuntimeSettings,
    pub(super) database: &'a Db,
    pub(super) kek: Arc<Kek>,
    pub(super) providers: Providers,
    pub(super) bus: afd_bus::Handle,
    pub(super) broker: Arc<afd_credential::credential::Broker>,
    pub(super) biller: Arc<dyn Biller>,
    pub(super) wake: afd_bus::wake::Wake,
    pub(super) turns: Turns,
    pub(super) admin_workspace: Option<Uuid7>,
    pub(super) storage_config: StorageConfig,
    pub(super) client: reqwest::Client,
    pub(super) memory_client: reqwest::Client,
    pub(super) stream_limit: afd_sse::StreamLimit,
    pub(super) frame_memory: af_stream::MemoryLimits,
    pub(super) analytics: Analytics,
}

pub(super) struct Native {
    pub(super) runs: RunService,
    pub(super) tasks: afd_fleet::durable_task::DurableTasks,
    pub(super) uploads: afd_fleet::upload::Uploads,
    pub(super) runners: Runners,
    pub(super) streams: afd_gateway::Gateway,
}

impl NativeInputs<'_> {
    pub(super) fn build(self) -> Native {
        let mut runs = run_plane(
            self.database.clone(),
            Sealing {
                kek: self.kek,
                cipher: af_wire::durable_task::CheckpointCipher::Aes256Gcm,
            },
            self.providers,
            self.bus.clone(),
            self.broker,
            self.biller,
            self.turns.notices(),
        );
        let mem_settings = &self.runtime.operations.hybrid_memory;
        let recall_timeout = mem_settings.recall_timeout();
        let hybrid_cfg = afd_memory::backend::hybrid::HybridConfig {
            openai_base_url: mem_settings.openai_base_url.clone(),
            llm_model: mem_settings.llm_model.clone(),
            embed_model: mem_settings.embed_model.clone(),
        };
        let key_source = Arc::new(super::memory_key::VaultMemoryKeySource::new(
            runs.vault.clone(),
            self.admin_workspace.clone(),
        ));
        let backend = Arc::new(afd_memory::backend::hybrid::PgHybridBackend::new(
            self.database.clone(),
            Entropy::new(),
            self.memory_client,
            hybrid_cfg,
            key_source,
        ));
        runs.memories = runs.memories.with_backend(backend, recall_timeout);
        runs.runs = runs
            .runs
            .with_workspace_mcp(self.mcp)
            .with_wake(self.wake.clone())
            .with_clock(self.runtime.clock)
            .with_checkpoint_resume(self.runtime.resume_from_checkpoint)
            .with_limits(run_limits(&self.runtime.operations.tuning))
            .with_web_workspace(self.admin_workspace.clone());
        let (tasks, upload_storage) = durable_task_plane(
            &mut runs,
            self.turns,
            self.admin_workspace,
            self.storage_config,
            self.client,
        );
        let uploads =
            afd_fleet::upload::Uploads::new(self.database.clone(), upload_storage, Entropy::new())
                .with_bus(self.bus.clone());
        let runners =
            Runners::new(self.database.clone(), Entropy::new()).with_clock(self.runtime.clock);
        let streams = afd_gateway::Gateway::new(afd_gateway::GatewayDependencies {
            recovery: afd_gateway::RecoverySettings {
                max_concurrent_assignments: self.runtime.assignments,
                ..afd_gateway::RecoverySettings::default()
            },
            database: self.database.clone(),
            runners: runners.clone(),
            runs: runs.clone(),
            bus: self.bus,
            stream_limit: self.stream_limit,
            wake: self.wake,
            frame_memory: self.frame_memory,
            wall_clock: Arc::new(af_core::clock::SystemClock),
            analytics: self.analytics,
            frames: afd_gateway::FrameCeilings::default(),
        });
        Native {
            runs,
            tasks,
            uploads,
            runners,
            streams,
        }
    }
}

/// The run plane's settings from the deployment file's `[runner.scheduling]` section.
fn run_limits(tuning: &crate::config::tuning::Tuning) -> afd_fleet::run::RunLimits {
    afd_fleet::run::RunLimits {
        assign_batch_size: tuning.runners.turns_per_assignment_pass,
        save_ceilings: tuning.save_ceilings,
        ..afd_fleet::run::RunLimits::default()
    }
}

/// The list page sizes from the deployment file's `[server]`.
pub(super) fn pages(api: crate::config::tuning::ApiTuning) -> afd_http::paging::Pages {
    afd_http::paging::Pages {
        list: af_validate::Ceiling::new(api.max_page_size, api.default_page_size),
        ..afd_http::paging::Pages::default()
    }
}

#[cfg(test)]
mod run_limit_tests {
    use super::run_limits;

    /// The compiled defaults of the file's sections are the run plane's own.
    #[test]
    fn the_file_defaults_are_the_run_planes_defaults() {
        let tuning = crate::config::tuning::Tuning::default();
        assert_eq!(run_limits(&tuning), afd_fleet::run::RunLimits::default());
    }

    /// A value the file sets is the value the run plane enforces.
    #[test]
    fn a_file_value_reaches_the_run_plane() {
        let tuning = crate::config::tuning::Tuning {
            runners: crate::config::tuning::RunnersTuning {
                turns_per_assignment_pass: 9,
            },
            ..crate::config::tuning::Tuning::default()
        };
        let limits = run_limits(&tuning);
        assert_eq!(limits.assign_batch_size, 9);
    }
}
