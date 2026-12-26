//! A production router over seams a test drives, and no datastore anywhere.
//!
//! The exonum testkit pattern the milestone names: real HTTP through the real
//! router, over the real layers, with the things that reach a network replaced
//! at their declared seams. What that buys is that the refusal matrix is proven
//! against the thing that ships — including the layer ORDER, which a test
//! calling a handler directly cannot see at all.
//!
//! # Every store is the REAL one, over datastores that answer nothing
//!
//! There is no seam between a store and its statements, deliberately: the SQL
//! is the parity target, so a fake store would prove a handler against SQL
//! nobody runs. Each store here therefore holds a pool over an address that
//! answers nothing ([`afd_db::Db::unreachable`]) and, where it needs one, a
//! bus that refuses the same way ([`afd_bus::test_util::unreachable`]). That is
//! exactly what a datastore outage looks like from the request path, and it
//! lets a suite prove the transport-class refusal (RULE ECL) without stopping a
//! container.
//!
//! This replaced eight hand-written `No*` stubs, one per service seam, each
//! spelling `Err(Error::datastore_unavailable())` in every method. They were
//! not wrong, they were REDUNDANT — and worse than redundant in one specific
//! way: a stub that INVENTS the refusal keeps agreeing with the suite after the
//! real store stops producing it. Deleting them also deleted the
//! `test-util` constructors that existed only to fabricate that error.
//!
//! A few stubs survive, and none is a uniform refusal — which is the line:
//! [`OneWorkspace`] answers ownership honestly so both halves of that matrix
//! stay reachable, [`NoWork`] answers a run plane's verbs with success so the
//! runner routes are reachable at all, and [`HarnessProviders`],
//! [`HarnessTeam`], [`RecordingWriteback`] and [`HarnessIngress`] answer or
//! record what their suites assert on. Each carries test LOGIC no real store
//! over a dead datastore could stand in for.
//!
//! A test that needs rows is an integration test, named `integration_*` and run
//! by `make test-integration`. This harness is for everything BEFORE the first
//! row is read.
#![allow(
    dead_code,
    unused_imports,
    reason = "shared across suites; each uses the subset its dimensions need"
)]
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::env::MapEnv;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::{Kek, SecretBytes};
use af_observability::Analytics;
use afd_admin::{Models as AdminModels, PlatformKeys};
use afd_api::router::{Dependencies, ReadyInputs, build};
use afd_api_tenant::services::FleetAccessStore;
use afd_approval::{AccessRestrictions, FleetRepositories, Inbox};
use afd_auth::account::AccountResolver;
use afd_auth::digest::Digest;
use afd_auth::error::Unavailable;
use afd_auth::mock::{MockAccounts, MockCapabilities, MockRunners, MockVerifier};
use afd_auth::principal::Subject;
use afd_auth::runner::{Liveness, RunnerLookup, RunnerRecord};
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::VerifyError;
use afd_billing::tenant::Billing;
use afd_credential::provider::Providers;
use afd_db::Db;
use afd_db::config::{DbRole, PoolConfig};
use afd_fleet_lifecycle::Fleets;
use afd_fleet_ops::RunnerRunHistory;
use afd_http::auth::Planes;
use afd_http::in_flight::DEFAULT_MAX_IN_FLIGHT;
use afd_http::services::SchedulePlane;
use afd_http::services::Shared as _;
use afd_memory::Memories;
use afd_runner::Runners;
use afd_sse::{Live, StreamLimit};
use afd_state::Credentials;
use afd_tenant::models::Models;
use afd_tenant::onboarding::Onboarding;
use afd_tenant::workspace::Workspaces;
use afd_turns::view::{History, Steer};
use afd_vault::Vault as SecretVault;
use axum::Router;
use jiff::Timestamp;

/// An AI app's calls to the MCP server.
pub(crate) mod app;
mod in_memory_api_keys;
mod readiness;
mod stubs_github;
mod stubs_identity;
mod stubs_ingress;
mod stubs_provider;

pub(crate) use self::in_memory_api_keys::InMemoryApiKeys;
pub(crate) use self::stubs_github::{GithubState, HarnessGithub};

use self::readiness::{NOWHERE_GITHUB, NOWHERE_SLACK, unreachable_pool};
mod stubs_runner;
mod stubs_runner_live;
mod stubs_tenant;
mod support;
mod team_faults;

/// Signed deliveries, as a provider would present them.
pub(crate) mod triggers;
pub(crate) mod webhook;

pub(crate) use self::stubs_identity::{RecordingWriteback, WroteBack};
pub(crate) use self::stubs_ingress::{HarnessIngress, Recorded, Scripted};
pub(crate) use self::stubs_provider::HarnessProviders;
pub(crate) use self::stubs_runner::NoWork;
pub(crate) use self::stubs_tenant::{
    DEPLOYMENT, FOREIGN_WORKSPACE, OWNED_WORKSPACE, OneWorkspace, Ownership,
};
pub(crate) use self::team_faults::{Failpoint, HarnessTeam, TeamStep};

pub(crate) use self::support::{
    ERROR_CODE, assert_reached_the_verb, bus, code_of, concrete_path, detail_of, error_code,
    exchange, field_of, file_runner, items, json_body, presented, problem, refusal_code, runner_id,
    send, send_with_headers, tenant, text,
};

/// A Postgres nobody is listening on.
///
/// Port 1 is reserved and unbound on every platform this builds for, so an
/// acquire fails on connection refusal rather than waiting out a timeout — the
/// difference between a suite that runs in milliseconds and one that runs in
/// acquire budgets.
const NOWHERE: &str = "postgres://runner:secret@127.0.0.1:1/agentsfleet";

/// The pool knob naming how long an acquire may spend before it reports.
const ACQUIRE_TIMEOUT_KNOB: &str = "DATABASE_ACQUIRE_TIMEOUT_MS";

/// What this harness sets it to — see [`unreachable_pool`].
const ACQUIRE_TIMEOUT_MS: &str = "50";

/// A fixed instant, so every row a verb writes is stamped predictably.
const FROZEN: Timestamp = Timestamp::constant(1_760_000_000, 0);

/// [`FROZEN`] as whole seconds — the unit a signed timestamp header carries.
///
/// A signature scheme that binds a timestamp is checked against
/// `services.now()`, which is this frozen instant and not the wall clock. A
/// test that built its timestamps from `SystemTime::now` would be sixty-odd
/// million seconds adrift and read every delivery as stale, whatever it was
/// actually testing.
pub(crate) fn frozen_unix_seconds() -> i64 {
    FROZEN.as_second()
}

/// The process key the secret store seals under.
///
/// Every router built by [`Fleet::new`] refuses at the pool before an envelope
/// is built, so for those this is only the key a `Vault` cannot be CONSTRUCTED
/// without — the invariant that type exists to carry. [`Fleet::live`] does
/// reach a vault, and a suite there seals through [`vault`] under this same
/// key, which is what makes a secret it stores openable by the router.
const FIXTURE_KEK: [u8; 32] = [0x11; 32];

/// A vault over `database`, sealing under the key the live routers open with.
///
/// A suite proving what a route does with a secret has to PUT one somewhere
/// first, and the only writer that produces a row the router can open is one
/// holding [`FIXTURE_KEK`]. Handing that key out instead would let a suite
/// build a vault under a different one and watch every read answer `None` —
/// which reads as "the route refuses unconfigured" and proves nothing.
pub(crate) fn vault(database: Db) -> SecretVault {
    SecretVault::new(
        database,
        Arc::new(Kek::from_bytes(FIXTURE_KEK)),
        Entropy::new(),
    )
}

/// Uses the same native billing and vault facilities as the live router.
pub(crate) fn durable_task_dependencies(
    database: Db,
) -> afd_fleet::durable_task::DurableTaskDependencies {
    afd_fleet::durable_task::DurableTaskDependencies {
        policy: afd_fleet::durable_task::policy::DurableTaskPolicy::default(),
        admin_workspace: None,
        github: None,
        storage: None,
        biller: Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone())),
        providers: Providers::new(
            database,
            Arc::new(Kek::from_bytes(FIXTURE_KEK)),
            Entropy::new(),
        ),
    }
}

/// The production ingress over `database`, for a suite that drives one of its
/// reads directly rather than through a delivery.
///
/// Its vault seals under [`FIXTURE_KEK`] and its bus is
/// [`afd_bus::test_util::unreachable`]; the reads a suite runs through it
/// reach neither.
pub(crate) fn unreachable_ingress(database: Db) -> afd_ingress::Ingress {
    afd_ingress::Ingress::new(
        database.clone(),
        vault(database.clone()),
        afd_turns::Turns::for_tests(database, afd_bus::test_util::unreachable()),
    )
}

/// The dashboard origin a login surface composes links against.
const FIXTURE_APP_URL: &str = "https://app.fixture.test";
/// The address the harness serves its MCP server under.
pub(crate) const FIXTURE_MCP_RESOURCE: &str = "https://mcp.fixture.test/mcp";

/// The seams a suite arranges, and the state the router is built over.
#[derive(Debug)]
pub(crate) struct Fleet {
    native: Option<Db>,
    creations: afd_fleet_lifecycle::Creations,
    ready: ReadyInputs,
    mock_runners: MockRunners,
    mock_accounts: MockAccounts,
    runner_lookup: HarnessRunners,
    account_resolver: HarnessAccounts,
    capabilities: MockCapabilities,
    api_keys: InMemoryApiKeys,
    authenticator:
        Planes<HarnessRunners, HarnessAccounts, MockCapabilities, MockVerifier, InMemoryApiKeys>,
    runners: Runners,
    runner_commands: afd_bus::Handle,
    runs: NoWork,
    tasks: afd_fleet::durable_task::DurableTasks,
    uploads: afd_fleet::upload::Uploads,
    subagents: afd_fleet::subagent::SubagentReads,
    workspaces: Ownership,
    workspace_directory: Workspaces,
    team: HarnessTeam,
    invite_mail: afd_mail::InviteMailer,
    cli_oauth_config: Option<afd_api_tenant::services::CliOAuthConfig>,
    /// The MCP server this harness serves, on by default.
    mcp: Option<afd_api_tenant::services::McpConfig>,
    fleets: Fleets,
    secrets: SecretVault,
    ingress: HarnessIngress,
    signup_writeback: RecordingWriteback,
    schedules: SchedulePlane,
    connectors: afd_connector::Connectors,
    github: HarnessGithub,
    platform_admin: Option<Uuid7>,
    /// Opening a personal account, over whatever pool this fixture holds.
    signups: afd_tenant::signup::Signups,
    /// What a signup event is verified against — `None` refuses every one.
    identity_webhook_secret: Option<SecretBytes>,
    /// Subjects passed to `on_user_deleted` during tests.
    evicted_subjects: Arc<std::sync::Mutex<Vec<String>>>,
    /// The dashboard base a connect relays through, parsed as boot parses it.
    dashboard_base: afd_connector::Dashboard,
    onboarding: Onboarding,
    approvals: Inbox,
    access: FleetAccessStore,
    repositories: FleetRepositories,
    events: History,
    live: Live,
    analytics: Analytics,
    interjector: afd_outbound::Interjector,
    steering: Steer,
    memories: Memories,
    billing: Billing,
    catalogue: Models,
    /// The tenant provider store: the same production value, over a pool that
    /// answers nothing and a fixture key that opens nothing.
    providers: HarnessProviders,
    runner_run_history: RunnerRunHistory,
    admin_models: AdminModels,
    platform_keys: PlatformKeys,
    checkpoint_keys: afd_fleet::durable_task::storage::CheckpointKeys,
    now: Timestamp,
}

/// Runner credential lookup backed either by the fast map or production Postgres.
#[derive(Debug, Clone)]
pub(crate) enum HarnessRunners {
    Mock(MockRunners),
    Live(Credentials),
}

impl RunnerLookup for HarnessRunners {
    async fn resolve_runner(&self, digest: &Digest) -> Result<Option<RunnerRecord>, Unavailable> {
        match self {
            Self::Mock(runners) => runners.resolve_runner(digest).await,
            Self::Live(runners) => runners.resolve_runner(digest).await,
        }
    }
}

/// Account resolution backed either by the fast map or production Postgres.
#[derive(Debug, Clone)]
pub(crate) enum HarnessAccounts {
    Mock(MockAccounts),
    Live(Credentials),
}

impl AccountResolver for HarnessAccounts {
    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        match self {
            Self::Mock(accounts) => accounts.resolve_subject(subject).await,
            Self::Live(accounts) => accounts.resolve_subject(subject).await,
        }
    }
}

/// How many streams a fixture instance carries.
///
/// Above anything a suite opens, so a stream refused in a test is refused by
/// the thing that test is about. The one suite that DOES prove the ceiling
/// lowers it with [`Fleet::carrying_at_most`].
const DEFAULT_STREAM_CEILING: usize = 64;

mod fleet;
mod fleet_access;
mod fleet_credentials;
mod fleet_seams;

pub(crate) mod native;

mod services;
