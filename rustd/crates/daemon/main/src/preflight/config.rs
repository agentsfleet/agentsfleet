//! What a validated environment resolved to.
//!
//! The TYPES, split from the reading beside them: `preflight.rs` answers "is
//! this environment usable and which knob is wrong", and this answers "what did
//! it turn out to be". A value of any type here means every knob it needs was
//! present and well formed, which is the property every accessor below relies
//! on — nothing downstream re-validates, and nothing downstream can.

use af_core::id::Uuid7;
use af_crypto::secret::{Kek, SecretBytes};
use afd_connector::Dashboard;
use afd_db::PoolConfig;
use afd_identity::ProviderSecret;

/// The identity provider a deployment has, when it has one.
///
/// Owned and complete: a value of this type means every knob the provider needs
/// was present and usable, so nothing downstream re-checks. The absence of one
/// is the other half of the rule — see [`identity`].
#[derive(Debug, Clone)]
pub struct IdentityConfig {
    /// The required `iss` claim, and the base the key-set URL derives from.
    pub issuer: Box<str>,
    /// The required `aud` claim.
    pub audience: Box<str>,
    /// An explicit key-set endpoint, when the derived one is not wanted.
    pub jwks_url: Option<Box<str>>,
    /// The provider API base a capability claim is read from.
    pub api_base: Box<str>,
    /// The secret that authorises that read.
    pub secret: ProviderSecret,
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
    pub(super) session_code_pepper: SecretBytes,
    pub(super) app_url: Dashboard,
    pub(super) api_url: Box<str>,
    pub(super) identity: IdentityConfig,
    pub(super) platform_admin_workspace: Option<Uuid7>,
    pub(super) checkpoint_storage:
        Option<garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>>,
    pub(super) slack_api_url: Option<Box<str>>,
    pub(super) hybrid_memory: Option<Box<HybridMemoryEnv>>,
    pub(super) identity_webhook_secret: Option<af_crypto::secret::SecretString>,
    pub(super) sse_max_streams: usize,
    pub(super) runner_wake: afd_bus::wake::Wake,
    pub(super) frame_memory: af_stream::MemoryLimits,
    pub(super) runner_listener: super::runner_listener::RunnerListenerConfig,
    pub(super) posthog: Option<PostHogConfig>,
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
}

/// Environment overrides for native Postgres hybrid memory (`MEMORY_OPENAI_API_KEY`, etc.).
#[derive(Debug)]
pub(super) struct HybridMemoryEnv {
    pub(super) api_key: af_crypto::secret::SecretString,
    pub(super) base_url: Option<Box<str>>,
    pub(super) llm_model: Option<Box<str>>,
    pub(super) embed_model: Option<Box<str>>,
}

/// Where product events go, when this deployment sends any.
///
/// A value of this type means a project key was present. The host stays an
/// `Option` inside it because the client's own default is the right answer for
/// every deployment that does not self-host.
#[derive(Debug, Clone)]
pub struct PostHogConfig {
    /// The project token events are captured against.
    pub project_key: Box<str>,
    /// The ingestion host, when this deployment names one.
    pub host: Option<Box<str>>,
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

    /// Optional native Postgres hybrid semantic memory configuration (`M269_001`).
    #[must_use]
    pub fn hybrid_memory_config(&self) -> Option<Box<afd_memory::backend::hybrid::HybridConfig>> {
        let env = self.hybrid_memory.as_deref()?;
        let settings = &self.runtime.operations.hybrid_memory;
        let pick = |override_val: Option<&str>, fallback: &str| {
            override_val
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(fallback)
                .to_owned()
        };
        Some(Box::new(afd_memory::backend::hybrid::HybridConfig {
            openai_base_url: pick(env.base_url.as_deref(), &settings.openai_base_url),
            openai_api_key: af_crypto::secret::SecretString::new(env.api_key.expose().to_owned()),
            llm_model: pick(env.llm_model.as_deref(), &settings.llm_model),
            embed_model: pick(env.embed_model.as_deref(), &settings.embed_model),
            seed_timeout: settings.seed_timeout(),
            recall_timeout: settings.recall_timeout(),
            ingest_timeout: settings.ingest_timeout(),
        }))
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

    /// Where this deployment's product events go, when it sends any.
    #[must_use]
    pub const fn posthog(&self) -> Option<&PostHogConfig> {
        self.posthog.as_ref()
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

    /// The key a device-flow verification code's digest is taken under.
    ///
    /// Held as the raw configured BYTES rather than as a decoded key, and that
    /// is a wire-format fact rather than an oversight: the HMAC is keyed with
    /// the sixty-four hexadecimal characters as text, and every digest stored in
    /// `identity.device_sessions` was taken that way. Decoding here would change
    /// every digest and silently invalidate every pending session.
    #[must_use]
    pub const fn session_code_pepper(&self) -> &SecretBytes {
        &self.session_code_pepper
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
