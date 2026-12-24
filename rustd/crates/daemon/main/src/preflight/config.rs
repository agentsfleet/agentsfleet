//! What a validated environment resolved to.
//!
//! The TYPES, split from the reading beside them: `preflight.rs` answers "is
//! this environment usable and which knob is wrong", and this answers "what did
//! it turn out to be". A value of any type here means every knob it needs was
//! present and well formed, which is the property every accessor below relies
//! on — nothing downstream re-validates, and nothing downstream can.

use af_core::id::Uuid7;
use af_crypto::secret::Kek;
use afd_api_tenant::services::McpConfig;
use afd_connector::Dashboard;
use afd_db::PoolConfig;
use afd_identity::ProviderSecret;

/// Which identity provider backs this deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdentityProvider {
    /// Hosted Clerk: uses Clerk's backend REST API for scopes, writeback, and `ak_` keys.
    #[default]
    Clerk,
    /// Self-hosted Rauthy (standard OIDC): discovers JWKS, primes at boot, and stores
    /// users (JIT), capabilities, and `ak_` keys in `agentsfleet` Postgres.
    Rauthy,
}

/// Clerk-only backend REST credentials, required iff [`IdentityProvider::Clerk`].
#[derive(Debug, Clone)]
pub struct ClerkBackendConfig {
    /// The provider API base a capability claim is read from.
    pub api_base: Box<str>,
    /// The secret that authorises that read.
    pub secret: ProviderSecret,
}

/// The identity provider a deployment has, when it has one.
///
/// Owned and complete: a value of this type means every knob the provider needs
/// was present and usable, so nothing downstream re-checks. The absence of one
/// is the other half of the rule — see [`identity`].
#[derive(Debug, Clone)]
pub struct IdentityConfig {
    /// Whether this deployment runs hosted Clerk or self-hosted Rauthy.
    pub provider: IdentityProvider,
    /// The required `iss` claim, and the base the key-set URL derives from.
    pub issuer: Box<str>,
    /// The required `aud` claim.
    pub audience: Box<str>,
    /// Public OAuth 2.0 client identifier for CLI login (`[identity] client_id`).
    pub client_id: Option<Box<str>>,
    /// The MCP server AI apps connect to, or `None` when `[mcp] resource_url`
    /// is unset and this deployment serves none.
    pub mcp: Option<McpConfig>,
    /// An explicit key-set endpoint, when the derived or discovered one is not wanted.
    pub jwks_url: Option<Box<str>>,
    /// Clerk backend API credentials, present iff `provider == IdentityProvider::Clerk`.
    pub clerk: Option<ClerkBackendConfig>,
    /// The explicit identity route; direct unless a trusted proxy was configured.
    pub transport: afd_identity::Transport,
}

/// What boot needs resolved before it opens anything.
#[derive(Debug)]
pub struct BootConfig {
    pub(crate) runtime: super::RuntimeSettings,
    pub(super) api_pool: PoolConfig,
    pub(super) bus: afd_bus::nats::Config,
    pub(super) kek: Kek,
    pub(super) app_url: Dashboard,
    pub(super) api_url: Box<str>,
    pub(super) identity: IdentityConfig,
    pub(super) platform_admin_workspace: Option<Uuid7>,
    pub(super) checkpoint_storage:
        Option<garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>>,
    pub(super) slack_api_url: Option<Box<str>>,
    pub(super) identity_webhook_secret: Option<af_crypto::secret::SecretString>,
    pub(super) sse_max_streams: usize,
    pub(super) runner_wake: afd_bus::wake::Wake,
    pub(super) frame_memory: af_stream::MemoryLimits,
    pub(super) runner_listener: super::runner_listener::RunnerListenerConfig,
    pub(super) posthog_host: Option<Box<str>>,
    pub(super) otlp: Option<af_otlp::OtlpConfig>,
    /// A test boot's stand-in for the vendors' token endpoints.
    #[cfg(feature = "test-util")]
    pub(super) exchanger: Option<std::sync::Arc<dyn afd_credential::credential::Exchanger>>,
    /// A test boot's connector vendor boundary; never an environment option.
    #[cfg(feature = "test-util")]
    pub(super) connector_endpoint: Option<String>,
    /// Web vendor clients supplied by a live test's local listeners.
    #[cfg(feature = "test-util")]
    pub(crate) web_clients: Option<Box<(af_providers::web::Parallel, af_providers::web::Exa)>>,
    /// A test boot's client for GitHub and checkpoint storage, pinned to a
    /// local GitHub stand-in; never an environment option.
    #[cfg(feature = "test-util")]
    pub(crate) github_client: Option<reqwest::Client>,
    /// Test-only override for JWKS cache TTL, stale grace, and refresh throttling.
    #[cfg(feature = "test-util")]
    pub(crate) identity_timing: Option<crate::identity::Timing>,
}

impl BootConfig {
    /// Private native listener settings, resolved before opening datastores.
    #[must_use]
    pub const fn runner_listener(&self) -> &super::runner_listener::RunnerListenerConfig {
        &self.runner_listener
    }

    /// Frame memory settings shared by every native runner session.
    #[must_use]
    pub const fn frame_memory(&self) -> af_stream::MemoryLimits {
        self.frame_memory
    }

    /// The validated queue is shared by every session in this replica.
    #[must_use]
    pub const fn runner_wake(&self) -> &afd_bus::wake::Wake {
        &self.runner_wake
    }

    /// Private storage configuration resolved before opening any connection.
    #[must_use]
    pub const fn checkpoint_storage(
        &self,
    ) -> Option<&garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>> {
        self.checkpoint_storage.as_ref()
    }

    /// Settings for the API role's Postgres pool.
    #[must_use]
    pub const fn api_pool(&self) -> &PoolConfig {
        &self.api_pool
    }

    /// Settings for the event bus: the NATS seeds and this deployment's namespace.
    #[must_use]
    pub const fn bus(&self) -> &afd_bus::nats::Config {
        &self.bus
    }

    /// How many concurrent event streams this instance carries.
    #[must_use]
    pub const fn sse_max_streams(&self) -> usize {
        self.sse_max_streams
    }

    /// Optional `PostHog` ingestion host when the `analytics-posthog` system vault bag is present.
    #[must_use]
    pub fn posthog_host(&self) -> Option<&str> {
        self.posthog_host.as_deref()
    }

    /// Where this deployment's telemetry goes, when it exports any.
    ///
    /// `None` is a daemon that boots, serves, and sends nothing — which is
    /// every developer's environment and every test, and is why the absence is
    /// a value here rather than a refusal at boot.
    #[must_use]
    pub const fn otlp(&self) -> Option<&af_otlp::OtlpConfig> {
        self.otlp.as_ref()
    }

    /// The master key every vault read is decrypted with.
    #[must_use]
    pub const fn kek(&self) -> &Kek {
        &self.kek
    }

    /// Where a person goes: the dashboard a login approval, a connector
    /// redirect and an invite link all hang off.
    #[must_use]
    pub const fn app_url(&self) -> &Dashboard {
        &self.app_url
    }

    /// This deployment's own base URL, as a minted credential records it.
    ///
    /// Read from configuration rather than from a request's `Host`, because a
    /// credential and the deployment that minted it are ONE fact: a
    /// client-asserted host would let the two disagree, and the row would then
    /// name a deployment that never issued it.
    #[must_use]
    pub const fn api_url(&self) -> &str {
        &self.api_url
    }

    /// The identity provider, which every boot has.
    ///
    /// Not optional: boot refuses without `OIDC_ISSUER` and `OIDC_AUDIENCE`.
    /// A deployment that wants only the runner plane still configures a
    /// provider; what it does not do is serve the tenant surface.
    #[must_use]
    pub const fn identity(&self) -> &IdentityConfig {
        &self.identity
    }

    /// The workspace this deployment's own platform credentials live in.
    ///
    /// A deployment that mints no
    /// third-party credentials still serves everything else, and refusing to
    /// boot would take the product down for an endpoint nobody called.
    #[must_use]
    pub const fn platform_admin_workspace(&self) -> Option<&Uuid7> {
        self.platform_admin_workspace.as_ref()
    }

    /// The test boot's stand-in for the vendors' token endpoints, when it set
    /// one.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn exchanger(&self) -> Option<std::sync::Arc<dyn afd_credential::credential::Exchanger>> {
        self.exchanger.clone()
    }

    /// This config, minting through `exchanger` in place of the vendors.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_exchanger(
        mut self,
        exchanger: std::sync::Arc<dyn afd_credential::credential::Exchanger>,
    ) -> Self {
        self.exchanger = Some(exchanger);
        self
    }

    /// The connector vendor boundary a test boot explicitly pinned.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn connector_endpoint(&self) -> Option<&str> {
        self.connector_endpoint.as_deref()
    }

    /// Pins a test boot's connector calls to a local vendor stand-in.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_connector_endpoint(mut self, endpoint: String) -> Self {
        self.connector_endpoint = Some(endpoint);
        self
    }

    /// Which Slack API the outbound posters post to: the knob's, or
    /// `slack.com`'s when this deployment named none — see
    /// [`super::SLACK_API_URL_KNOB`].
    #[must_use]
    pub fn slack_api_base(&self) -> &str {
        self.slack_api_url
            .as_deref()
            .unwrap_or(afd_connector::slack::SLACK_API_BASE)
    }

    /// What a signup event from the identity provider is verified against.
    ///
    /// `None` refuses every delivery — see [`super::IDENTITY_WEBHOOK_SECRET_KNOB`].
    #[must_use]
    pub fn identity_webhook_secret(&self) -> Option<&af_crypto::secret::SecretString> {
        self.identity_webhook_secret.as_ref()
    }
}
