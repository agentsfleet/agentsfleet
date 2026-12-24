//! The three parameter objects the serving plane is built from.
//!
//! They sit apart from `mod.rs` along the line between what the plane IS and
//! what it is HANDED. Each of these exists for the same reason — a
//! constructor that already takes seven arguments cannot take eight more
//! without a caller being able to transpose two of them silently — so they
//! belong together, and the plane itself is easier to read without them
//! between its constructor and its trait impl.
//!
//! Re-exported from the parent, so every caller still names them there.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::{Kek, SecretBytes};
use af_observability::Analytics;
use afd_connector::Dashboard;
use afd_db::Db;
use afd_sse::Live;

use crate::identity::{ApiKeysBackend, Capabilities, Directory, Sessions, SignupWriteback};

/// Everything [`ServingPlane::new`] is assembled from.
///
/// A parameter object rather than eight positional arguments, and not only to
/// satisfy a lint. Each field is CONNECTED or BUILT before it gets here, which
/// is the property the constructor's own note is about — boot has already
/// proven the pools answer and read this deployment's platform credentials out of the vault. Naming
/// them at the call site is what makes that readable in one place.
#[derive(Debug)]
pub struct PlaneParts {
    /// Validated deployment clocks and recovery budgets.
    pub runtime: crate::preflight::RuntimeSettings,
    /// Storage and GitHub share a guarded pool of their own.
    pub storage_client: reqwest::Client,
    /// The API role's Postgres pool, open and proven.
    pub database: Db,
    /// One process-wide notification backend chosen during boot.
    pub bus: afd_bus::Handle,
    /// Validated per-replica scheduling queue.
    pub runner_wake: afd_bus::wake::Wake,
    /// Validated receive and send memory limits.
    pub frame_memory: af_stream::MemoryLimits,
    /// The master key every stored credential is sealed under.
    ///
    /// Already shared: `preflight` resolved and validated it and refuses boot
    /// without one, so every store below that opens a sealed row takes the SAME
    /// key — Milestone Invariant 3 as an ownership fact rather than as a rule
    /// about who reads which variable.
    pub kek: Arc<Kek>,
    /// Where a subject's capability claim is read from.
    pub capabilities: Capabilities,
    /// What verifies a browser session or CLI OAuth token.
    pub sessions: Sessions,
    /// What tells the provider a new account's tenant.
    pub signup_writeback: SignupWriteback,
    /// Provider-owned or Postgres-backed API-key verification and CRUD (`ak_...`).
    pub api_keys: ApiKeysBackend,
    /// Runner and user-subject directory (with JIT bootstrap in Rauthy mode).
    pub directory: Directory,
    /// The credential broker, built before the plane because it reads the
    /// vault, which is asynchronous where this constructor is not.
    pub broker: Arc<afd_credential::credential::Broker>,
    /// Where product events go, holding its own absence.
    ///
    /// A deployment naming no `PostHog` project reports nothing, and a caller that
    /// had to ask before reporting is a caller that can forget.
    pub analytics: Analytics,
    /// The live-stream surface over the bus boot connected.
    ///
    /// Built before the plane because opening the bus is asynchronous where
    /// this constructor is not.
    pub live: Live,
    /// What the device-flow login surface needs from configuration.
    pub login: LoginConfig,
    /// The workspace holding this deployment's own platform secrets.
    ///
    /// `None` for a deployment that configured none. Threaded through rather
    /// than re-read, because `preflight` has already parsed and validated it
    /// and a second reader could disagree with the first.
    pub platform_admin_workspace: Option<Uuid7>,
    /// Platform-owned R2 endpoint/bucket and vault reference, never a fleet option.
    pub checkpoint_storage:
        Option<garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>>,
    /// What a signup event from the identity provider is verified against.
    ///
    /// Threaded through rather than re-read, for the reason
    /// [`PlaneParts::platform_admin_workspace`] is: `preflight` has already
    /// resolved it and a second reader could disagree with the first. `None`
    /// refuses every delivery — see `preflight::IDENTITY_WEBHOOK_SECRET_KNOB`.
    pub identity_webhook_secret: Option<SecretBytes>,
    /// Which Slack API an interim message is posted to — the outbound
    /// worker's, resolved once by `preflight`.
    pub slack_api_base: String,
    /// The pool the connector token exchange and site listing go out on.
    ///
    /// Built by boot rather than here, so a client that will not build
    /// refuses boot before this constructor runs — see `crate::credentials`.
    pub vendor_client: reqwest::Client,
    /// Dedicated pool for `[memory.hybrid]` `OpenAI` calls sized to configured memory timeouts.
    pub memory_client: reqwest::Client,
}

/// Public deployment origins and OAuth 2.0 CLI discovery settings.
#[derive(Debug, Clone)]
pub struct LoginConfig {
    /// Public OAuth 2.0 CLI login discovery payload, or `None` when `[identity] client_id` is unset.
    pub cli_oauth: Option<afd_api_tenant::services::CliOAuthConfig>,
    /// The MCP server AI apps connect to, or `None` when `[mcp] resource_url` is unset.
    pub mcp: Option<afd_api_tenant::services::McpConfig>,
    /// Where a person goes for the `agentsfleet` web facade.
    pub app_url: Dashboard,
    /// This deployment's own base URL, as a minted credential records it.
    pub api_url: Box<str>,
}

/// The native PostgreSQL schedule plane: NATS timer wake bus and shared turns
/// ledger.
pub(super) fn schedule_plane(
    database: &Db,
    bus: afd_bus::Handle,
    turns: afd_turns::Turns,
) -> afd_http::services::SchedulePlane {
    afd_http::services::SchedulePlane::new(
        afd_cron::Schedules::new(database.clone(), Entropy::new())
            .with_bus(bus)
            .with_activity_notices(turns.notices()),
        afd_cron::Fire::new(turns),
        Entropy::new(),
    )
}
