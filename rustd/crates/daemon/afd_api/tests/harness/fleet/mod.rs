//! Shared production-store setup for outage and live HTTP fixtures.

mod clients;
mod setup;

use super::*;
pub(super) use clients::interjector_at;
use clients::{connectors, interjector, schedules};

/// One durable ledger shared by this fixture's turn producers.
pub(crate) fn turns(database: &Db, bus: &afd_bus::Handle) -> afd_turns::Turns {
    afd_turns::Turns::for_tests(database.clone(), bus.clone())
}

impl Fleet {
    /// Uses the same store wiring with a live credential directory and database.
    pub(crate) fn live(database: Db, subject: &str, scopes: ScopeSet) -> Self {
        let who = Subject::new(subject).expect("the fixture subject is not blank");
        let mut fleet = Self::stores(database.clone(), InMemoryApiKeys::new());
        let credentials = Credentials::new(database);
        fleet.runner_lookup = HarnessRunners::Live(credentials.clone());
        fleet.account_resolver = HarnessAccounts::Live(credentials);
        fleet.capabilities = MockCapabilities::new().with(&who, scopes);
        fleet.authenticator = Planes::with_api_keys(
            fleet.runner_lookup.clone(),
            fleet.account_resolver.clone(),
            fleet.capabilities.clone(),
            MockVerifier::refusing(VerifyError::NotConfigured),
            fleet.api_keys.clone(),
        );
        fleet
    }

    /// Uses real stores over unreachable dependencies for the refusal matrix.
    pub(crate) fn new() -> Self {
        Self::stores(
            Db::unreachable(&unreachable_pool()),
            InMemoryApiKeys::unavailable_crud(),
        )
    }

    /// Streams through `bus` while setting the stream ceiling for the load ladder.
    pub(crate) fn with_stream_capacity(mut self, bus: afd_bus::Handle, capacity: usize) -> Self {
        self.runner_commands = bus.clone();
        self.live = Live::new(bus, StreamLimit::new(capacity));
        self
    }

    /// Configures a live R2 fixture store for multipart upload route tests.
    pub(crate) fn with_upload_storage(
        mut self,
        database: Db,
        storage: Arc<afd_fleet::durable_task::storage::R2CheckpointStore>,
    ) -> Self {
        self.uploads = afd_fleet::upload::Uploads::new(database, Some(storage), Entropy::new())
            .with_bus(self.runner_commands.clone());
        self
    }

    /// Configures the scriptable GitHub repository and branch directory state.
    pub(crate) fn with_github(self, state: GithubState) -> Self {
        self.github.set_state(state);
        self
    }

    fn stores(database: Db, api_keys: InMemoryApiKeys) -> Self {
        let Inputs {
            database,
            bus,
            ledger,
            providers,
            mock_runners,
            mock_accounts,
            runner_lookup,
            account_resolver,
            capabilities,
            authenticator,
        } = Inputs::new(database, api_keys.clone());
        Self {
            native: None,
            ready: ReadyInputs {
                database: true,
                queue: true,
            },
            mock_runners,
            mock_accounts,
            runner_lookup,
            account_resolver,
            capabilities,
            api_keys,
            authenticator,
            runners: Runners::new(database.clone(), Entropy::new()),
            runner_commands: bus.clone(),
            runner_run_history: RunnerRunHistory::new(database.clone()),
            admin_models: AdminModels::new(database.clone(), Entropy::new()),
            platform_keys: PlatformKeys::new(database.clone()),
            checkpoint_keys: afd_fleet::durable_task::storage::CheckpointKeys::new(
                database.clone(),
                afd_vault::Vault::new(
                    database.clone(),
                    Arc::new(Kek::from_bytes(FIXTURE_KEK)),
                    Entropy::new(),
                ),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
            runs: NoWork::default(),
            tasks: tasks(&database, &bus, &ledger),
            uploads: afd_fleet::upload::Uploads::new(database.clone(), None, Entropy::new()),
            subagents: afd_fleet::subagent::SubagentReads::new(database.clone()),
            creations: setup::creations(&database, &ledger),
            workspaces: Ownership::Stub(OneWorkspace::fixed()),
            workspace_directory: Workspaces::new(database.clone(), Entropy::new()),
            team: HarnessTeam::new(database.clone()),
            invite_mail: afd_mail::InviteMailer::new(vault(database.clone())),
            cli_oauth_config: Some(afd_api_tenant::services::CliOAuthConfig {
                issuer: "https://identity.example.test".into(),
                client_id: "fixture-cli-client-id".into(),
                app_url: FIXTURE_APP_URL.into(),
            }),
            mcp: afd_api_tenant::services::McpConfig::parse(
                FIXTURE_MCP_RESOURCE,
                "https://identity.example.test",
            ),
            fleets: clients::fleets(&database),
            secrets: vault(database.clone()),
            connectors: connectors(&database),
            github: HarnessGithub::default(),
            interjector: interjector(&database),
            signup_writeback: RecordingWriteback::accepting(),
            ingress: clients::ingress(&database, &ledger),
            schedules: schedules(&database, &ledger),
            platform_admin: None,
            signups: afd_tenant::signup::Signups::new(database.clone(), Entropy::new()),
            identity_webhook_secret: None,
            evicted_subjects: Arc::new(std::sync::Mutex::new(Vec::new())),
            onboarding: Onboarding::new(database.clone()),
            approvals: Inbox::new(database.clone(), bus.clone(), ledger.clone()),
            access: FleetAccessStore::new(
                AccessRestrictions::new(database.clone(), Entropy::new()),
                Inbox::new(database.clone(), bus, ledger.clone()),
            ),
            repositories: FleetRepositories::new(database.clone(), Entropy::new()),
            events: History::new(database.clone()),
            live: Live::detached(StreamLimit::new(DEFAULT_STREAM_CEILING)),
            analytics: Analytics::silent(),
            steering: Steer::new(ledger),
            memories: Memories::new(database.clone(), Entropy::new()),
            billing: Billing::new(database.clone()),
            catalogue: Models::new(database),
            providers,
            dashboard_base: clients::dashboard(),
            now: FROZEN,
        }
    }
}

/// Process-local dependency handles, created once before field assembly.
struct Inputs {
    database: Db,
    bus: afd_bus::Handle,
    ledger: afd_turns::Turns,
    providers: HarnessProviders,
    mock_runners: MockRunners,
    mock_accounts: MockAccounts,
    runner_lookup: HarnessRunners,
    account_resolver: HarnessAccounts,
    capabilities: MockCapabilities,
    authenticator:
        Planes<HarnessRunners, HarnessAccounts, MockCapabilities, MockVerifier, InMemoryApiKeys>,
}

impl Inputs {
    fn new(database: Db, api_keys: InMemoryApiKeys) -> Self {
        let mock_runners = MockRunners::new();
        let mock_accounts = MockAccounts::new();
        let runner_lookup = HarnessRunners::Mock(mock_runners.clone());
        let account_resolver = HarnessAccounts::Mock(mock_accounts.clone());
        let capabilities = MockCapabilities::new();
        let authenticator = Planes::with_api_keys(
            runner_lookup.clone(),
            account_resolver.clone(),
            capabilities.clone(),
            MockVerifier::refusing(VerifyError::NotConfigured),
            api_keys,
        );
        let bus = afd_bus::test_util::unreachable();
        let ledger = turns(&database, &bus);
        let providers = HarnessProviders::Live(Providers::new(
            database.clone(),
            Arc::new(Kek::from_bytes(FIXTURE_KEK)),
            Entropy::new(),
        ));
        Self {
            database,
            bus,
            ledger,
            providers,
            mock_runners,
            mock_accounts,
            runner_lookup,
            account_resolver,
            capabilities,
            authenticator,
        }
    }
}

fn tasks(
    database: &Db,
    bus: &afd_bus::Handle,
    ledger: &afd_turns::Turns,
) -> afd_fleet::durable_task::DurableTasks {
    afd_fleet::durable_task::DurableTasks::new(
        afd_fleet::run::Runs::new(database.clone(), bus.clone(), Entropy::new()),
        ledger.clone(),
        durable_task_dependencies(database.clone()),
    )
}
