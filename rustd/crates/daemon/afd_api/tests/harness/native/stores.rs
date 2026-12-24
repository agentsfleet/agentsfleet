//! The live run plane shares its existing pools and keys with the gateway.

use super::super::*;
use afd_fleet::run::{RunService, Runs};
use afd_gateway::{Gateway, GatewayDependencies};

impl Fleet {
    pub(crate) fn with_native_gateway(mut self, database: Db) -> Self {
        self.native = Some(database);
        self
    }

    pub(crate) fn with_live_runs(mut self, database: Db) -> Self {
        let service = self.native_run_service(database);
        self.runs = NoWork::live(service);
        self
    }

    pub(crate) fn with_live_run_service(mut self, service: RunService) -> Self {
        self.runs = NoWork::live(service);
        self
    }

    pub(crate) fn native_run_service(&self, database: Db) -> RunService {
        let bus = self.runner_commands.clone();
        let biller = Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone()));
        let key = Arc::new(Kek::from_bytes(FIXTURE_KEK));
        RunService {
            // The task owner the router serves, as the daemon's plane wires it.
            durable_task_reports: Some(Arc::new(self.tasks.clone())),
            turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(
                afd_fleet::durable_task::storage::CheckpointKeys::new(
                    database.clone(),
                    afd_vault::Vault::new(database.clone(), Arc::clone(&key), Entropy::new()),
                    af_wire::durable_task::CheckpointCipher::default(),
                ),
            ),
            runs: Runs::new(database.clone(), bus, Entropy::new()),
            accounts: afd_billing::Accounts::new(database.clone()),
            biller,
            memories: Memories::new(database.clone(), Entropy::new()),
            providers: self.providers.store().clone(),
            vault: afd_vault::Vault::new(database.clone(), key, Entropy::new()),
            broker: Arc::new(afd_credential::credential::Broker::new(
                Arc::new(afd_credential::secrets::Registry::default()),
                Arc::new(afd_credential::credential::Vendors::new(
                    database.clone(),
                    afd_credential::credential::platform::Platform::empty(),
                    afd_identity::direct(af_core::timing::STREAM_ANSWER_TIMEOUT)
                        .build()
                        .expect("unused vendor boundary"),
                )),
            )),
            restrictions: AccessRestrictions::new(database.clone(), Entropy::new()),
            thread: Arc::new(afd_fleet::run::history::Conversations::new(database)),
        }
    }

    fn native_gateway(&self, database: Db) -> Gateway {
        let bus = self.runner_commands.clone();
        let runs = self.native_run_service(database.clone());
        Gateway::new(GatewayDependencies {
            recovery: afd_gateway::RecoverySettings::default(),
            database,
            runners: self.runners.clone(),
            runs,
            bus,
            stream_limit: self.live.stream_limit().clone(),
            wake: afd_bus::wake::Wake::default(),
            frame_memory: af_stream::MemoryLimits::default(),
            wall_clock: Arc::new(af_core::clock::SystemClock),
            analytics: self.analytics.clone(),
            frames: afd_gateway::FrameCeilings::default(),
        })
    }
}

impl afd_http::services::RunnerStreams for Fleet {
    async fn open(
        &self,
        runner: afd_auth::principal::Runner,
        request: axum::extract::Request,
    ) -> axum::response::Response {
        use afd_http::services::RunnerStreams as _;
        match &self.native {
            Some(database) => {
                self.native_gateway(database.clone())
                    .open(runner, request)
                    .await
            }
            None => self.runs.open(runner, request).await,
        }
    }
}
