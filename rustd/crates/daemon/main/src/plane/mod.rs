//! The composition root: every seam the router is generic over, chosen once.
//!
//! `afd_api` names no directory, no capability provider and no store — it takes
//! them as type parameters behind two traits, so the HTTP shell can be driven
//! by an in-memory directory in a test and by Postgres in production without
//! either knowing about the other. This is the file where production says which
//! is which, and it is the ONLY file that does.
//!
//! # Why the probe half stays its own type
//!
//! [`LiveDependencies`] answers `/readyz` and nothing else. It could have been
//! folded in here — it is two handles — and it is not, because the two halves
//! answer different questions: a probe reports whether an instance should take
//! traffic, and the services below are what a verb acts through. A readiness
//! check that grew a `runners()` method would be a probe that knows about the
//! runner plane.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use af_observability::Analytics;
use afd_api::router::{Dependencies, ReadyInputs};
use afd_fleet::run::RunService;
use afd_http::auth::Planes;
use afd_runner::Runners;
use afd_sse::Live;
use afd_state::Credentials;

use crate::identity::{ApiKeysBackend, Capabilities, Sessions, SignupWriteback};
use crate::probes::LiveDependencies;

/// The authenticator this daemon serves both planes through.
pub type Authenticator = Planes<Credentials, Capabilities, Sessions, ApiKeysBackend>;

/// Everything one request is served through, in production.
///
/// Grouped the way it is built: the request-path handles every verb touches
/// sit here, and each surface's stores sit in the group its builder returns.
#[derive(Debug)]
pub struct ServingPlane {
    creations: afd_fleet_lifecycle::Creations,
    tenant: stores::Tenant,
    admin: stores::Admin,
    activity: stores::Activity,
    outbound: surfaces::Outbound,
    login: surfaces::Login,
    probes: LiveDependencies,
    signup_writeback: SignupWriteback,
    capabilities: Capabilities,
    api_keys: ApiKeysBackend,
    authenticator: Authenticator,
    runners: Runners,
    runs: RunService,
    runner_streams: afd_gateway::Gateway,
    runner_commands: afd_bus::Handle,
    tasks: afd_fleet::durable_task::DurableTasks,
    subagents: afd_fleet::subagent::SubagentReads,
    /// What a signup event from the identity provider is verified against.
    identity_webhook_secret: Option<SecretBytes>,
    platform_admin_workspace: Option<Uuid7>,
    storage_credential_name: Box<str>,
    live: Live,
    analytics: Analytics,
    /// The page sizes every list route is bounded by (`[server]`).
    pages: afd_http::paging::Pages,
}

impl ServingPlane {
    /// One native session owner shared by the router and supervised runtime.
    #[must_use]
    pub fn runner_streams(&self) -> &afd_gateway::Gateway {
        &self.runner_streams
    }

    /// The durable-task owner, whose checkpoint maintenance boot supervises.
    #[must_use]
    pub const fn durable_tasks(&self) -> &afd_fleet::durable_task::DurableTasks {
        &self.tasks
    }

    /// The run service shared by the runner plane and the expiry reaper timer.
    #[must_use]
    pub const fn runs(&self) -> &RunService {
        &self.runs
    }

    /// The ledger biller enforcing start-gate balance checks.
    #[must_use]
    pub fn biller(&self) -> Arc<dyn afd_billing::biller::Biller> {
        Arc::clone(&self.runs.biller)
    }

    /// The runner registry shared by the runner plane and host-connection heartbeat reaper.
    #[must_use]
    pub const fn runners(&self) -> &Runners {
        &self.runners
    }

    /// The approval inbox whose expired gates the timer dispatcher sweeps.
    #[must_use]
    pub const fn approvals(&self) -> &afd_approval::Inbox {
        &self.activity.approvals
    }

    /// The connector plane whose in-flight background webhook registrations drain on shutdown.
    #[must_use]
    pub const fn connectors(&self) -> &afd_connector::Connectors {
        &self.outbound.connectors
    }

    /// Keeps a daemon integration lane's connector calls on its local vendor.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_connector_endpoint(mut self, endpoint: Option<&str>) -> Self {
        if let Some(endpoint) = endpoint {
            self.outbound.connectors = self.outbound.connectors.pointed_at(endpoint.to_owned());
        }
        self
    }

    /// Routes daemon web operations through a test's instrumented endpoints.
    #[cfg(feature = "test-util")]
    pub(crate) fn with_web_clients(
        mut self,
        clients: Option<(af_providers::web::Parallel, af_providers::web::Exa)>,
    ) -> Self {
        if let Some((parallel, exa)) = clients {
            self.runs.runs = self.runs.runs.with_web_clients(
                parallel,
                exa,
                Arc::new(af_core::clock::SystemClock),
            );
        }
        self
    }

    /// Assembles the plane over already-connected pools.
    ///
    /// Takes them CONNECTED rather than taking configuration, for the reason
    /// `LiveDependencies` does: boot has already proven they answer, and a
    /// second way to reach a datastore is a second thing to drift.
    ///
    /// The credential directory and the runner store share the api-role pool
    /// deliberately. Both are on the request path — the directory on every
    /// authenticated call, the store on every runner verb — so a separate pool
    /// for either would let one starve while the other sat idle.
    ///
    /// The broker arrives built after boot resolves platform credentials.
    ///
    /// The KEK arrives already shared. `preflight` resolved and validated it
    /// before this point and refuses boot without one, so every store below
    /// that opens a sealed row takes the SAME key — which is Milestone
    /// Invariant 3 as an ownership fact rather than as a rule about who reads
    /// which variable.
    ///
    /// Two handles are built first because several groups take a share:
    ///
    /// - ONE provider store, read by two planes. The run verb resolves which
    ///   key a run dials with; the tenant surface reads and writes the row that
    ///   decides it. A `Providers` is a pool handle and an `Arc` over the
    ///   process key, so a clone shares one connection set and one key —
    ///   building a second would mean two values that could be pointed at
    ///   different keys by a later edit.
    /// - ONE turns ledger, shared by every producer. A second value would
    ///   be a second place a deployment could point at a different pool, and
    ///   the whole point of the ledger is that acceptance has one home. The
    ///   outbound group takes it by value, so it is built after every group
    ///   that clones it.
    ///
    /// The run plane is last, because it takes the pool and the key by
    /// value.
    #[must_use]
    pub fn new(parts: PlaneParts) -> Self {
        let common = construction::Common::new(&parts);
        let tuning = parts.runtime.operations.tuning.clone();
        let (database, kek) = (parts.database, parts.kek);
        let stores = build_stores(&database, &kek, &common, &tuning);
        let (durable_task_turns, memory_client) =
            (common.turns.clone(), parts.vendor_client.clone());
        let outbound = surfaces::outbound(
            &database,
            &kek,
            surfaces::OutboundParts {
                platform_admin: parts.platform_admin_workspace.clone(),
                bus: parts.bus.clone(),
                schedule_caps: parts.runtime.operations.schedule_caps,
                turns: common.turns,
                vendor_client: parts.vendor_client,
                slack_api_base: parts.slack_api_base,
                tuning: tuning.clone(),
            },
        );
        let storage_credential_name = parts
            .checkpoint_storage
            .as_ref()
            .map_or(afd_vault::platform::DEFAULT_STORAGE_CREDENTIAL, |cfg| {
                cfg.credential_name.as_str()
            })
            .into();
        let native = construction::NativeInputs {
            mcp: outbound.connectors.mcp(),
            runtime: parts.runtime,
            database: &database,
            kek,
            providers: common.providers,
            bus: parts.bus.clone(),
            broker: parts.broker,
            biller: common.biller,
            wake: parts.runner_wake,
            turns: durable_task_turns,
            admin_workspace: parts.platform_admin_workspace.clone(),
            storage_config: parts.checkpoint_storage,
            client: common.github_client,
            memory_client,
            stream_limit: parts.live.stream_limit().clone(),
            frame_memory: parts.frame_memory,
            analytics: parts.analytics.clone(),
        }
        .build();
        Self::assemble(
            database,
            common.creations,
            stores,
            outbound,
            native,
            storage_credential_name,
            &tuning,
            PlaneTail {
                login: parts.login,
                signup_writeback: parts.signup_writeback,
                capabilities: parts.capabilities,
                sessions: parts.sessions,
                api_keys: parts.api_keys,
                bus: parts.bus,
                identity_webhook_secret: parts.identity_webhook_secret,
                platform_admin_workspace: parts.platform_admin_workspace,
                live: parts.live,
                analytics: parts.analytics,
            },
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal assembly helper keeping Plane::new within method length limits"
    )]
    fn assemble(
        database: afd_db::Db,
        creations: afd_fleet_lifecycle::Creations,
        (tenant, admin, activity): (stores::Tenant, stores::Admin, stores::Activity),
        outbound: surfaces::Outbound,
        native: construction::Native,
        storage_credential_name: Box<str>,
        tuning: &crate::config::tuning::Tuning,
        tail: PlaneTail,
    ) -> Self {
        Self {
            creations,
            tenant,
            admin,
            activity,
            outbound,
            login: surfaces::login(tail.login),
            probes: LiveDependencies::new(database.clone(), tail.bus.clone()),
            signup_writeback: tail.signup_writeback,
            subagents: afd_fleet::subagent::SubagentReads::new(database.clone()),
            capabilities: tail.capabilities.clone(),
            api_keys: tail.api_keys.clone(),
            authenticator: authenticator(database, tail.capabilities, tail.sessions, tail.api_keys),
            runners: native.runners,
            runner_streams: native.streams,
            runner_commands: tail.bus,
            runs: native.runs,
            tasks: native.tasks,
            identity_webhook_secret: tail.identity_webhook_secret,
            platform_admin_workspace: tail.platform_admin_workspace,
            storage_credential_name,
            live: tail.live,
            analytics: tail.analytics,
            pages: construction::pages(&tuning.api),
        }
    }
}

struct PlaneTail {
    login: LoginConfig,
    signup_writeback: SignupWriteback,
    capabilities: Capabilities,
    sessions: Sessions,
    api_keys: ApiKeysBackend,
    bus: afd_bus::Handle,
    identity_webhook_secret: Option<SecretBytes>,
    platform_admin_workspace: Option<Uuid7>,
    live: Live,
    analytics: Analytics,
}

fn build_stores(
    database: &afd_db::Db,
    kek: &Arc<af_crypto::secret::Kek>,
    common: &construction::Common,
    tuning: &crate::config::tuning::Tuning,
) -> (stores::Tenant, stores::Admin, stores::Activity) {
    (
        stores::tenant(
            database,
            kek,
            &common.providers,
            &common.turns.notices(),
            crate::config::tuning::seconds(tuning.mail.send_timeout_seconds),
        ),
        stores::admin(database),
        stores::activity(database, kek, &common.turns),
    )
}

fn authenticator(
    database: afd_db::Db,
    capabilities: Capabilities,
    sessions: Sessions,
    api_keys: ApiKeysBackend,
) -> Authenticator {
    Planes::with_api_keys(Credentials::new(database), capabilities, sessions, api_keys)
}

mod config;
mod construction;
mod memory_key;
mod platform;
mod run_plane;
mod services;
mod stores;
mod surfaces;

pub use self::config::{LoginConfig, PlaneParts};

impl Dependencies for ServingPlane {
    fn probe(&self) -> impl Future<Output = ReadyInputs> + Send {
        self.probes.probe()
    }
}

/// The plane, ready to hand to the router (`Arc` avoids cloning registries per request).
pub type Shared = Arc<ServingPlane>;

#[cfg(test)]
mod evict_tests;
#[cfg(test)]
mod tests;
