//! Every reason boot cannot proceed, gathered before anything opens a socket.
//!
//! # Why this collects rather than exits
//!
//! A boot that exits at each check in turn leaves an operator holding three
//! unset knobs to fix one, restart, and learn about the second. An operator
//! needs all of them in one output, and the shape that gets there is a
//! function that RETURNS its faults instead of ending the process in the
//! middle of one.
//!
//! That is also the only shape a test can drive. `std::process::exit` inside a
//! library is unobservable without spawning a child, so the exit lives in
//! `main` and nowhere else — the library's job is to decide, `main`'s job is to
//! report and set a status.
//!
//! # Order
//!
//! Every knob is read and validated BEFORE any connection is attempted, which
//! is what makes "a malformed key refuses boot" a promise rather than a race:
//! there is no window in which a daemon with an unusable KEK has already
//! opened a listening socket.

mod checkpoint;
mod config;
mod identity;
#[cfg(test)]
mod identity_proxy_tests;
#[cfg(test)]
mod knob_tests;
mod knobs;
mod otlp;
mod read;
pub mod runner_listener;
pub(crate) mod runtime;
#[cfg(test)]
mod runtime_tests;

pub use self::checkpoint::CHECKPOINT_STORAGE_KNOB;
pub use self::config::{BootConfig, ClerkConfig, IdentityConfig, IdentityProvider};
pub use self::runtime::RuntimeSettings;
use af_otlp::OtlpConfig;

pub use self::knobs::{
    API_URL_KNOB, APP_URL_KNOB, ENCRYPTION_MASTER_KEY_KNOB, IDENTITY_HTTP_PROXY_URL_KNOB,
    IDENTITY_PROVIDER_KNOB, IDENTITY_WEBHOOK_SECRET_KNOB, MCP_RESOURCE_URL_KNOB,
    OIDC_AUDIENCE_KNOB, OIDC_CLIENT_ID_KNOB, OIDC_ISSUER_KNOB, OIDC_JWKS_URL_KNOB,
    PLATFORM_ADMIN_WORKSPACE_KNOB, PROVIDER_API_BASE_KNOB, PROVIDER_SECRET_KNOB,
    SLACK_API_URL_KNOB,
};

use self::knobs::{API_URL_DEFAULT, APP_URL_DEFAULT, POSTHOG_HOST_KNOB, WHY_DATABASE, WHY_NATS};

use self::read::{classify, identity, is_set, read_kek};

use af_core::env::{EnvSource, optional};
use af_core::id::Uuid7;
use af_crypto::secret::Kek;
use afd_connector::Dashboard;
use afd_db::config::{DbRole, PoolConfig};

#[doc(inline)]
pub use crate::error::{Fault, Refusal};

/// Reads every boot knob, reporting ALL faults rather than the first.
///
/// # Errors
/// Returns a [`Refusal`] naming every knob that is unset or unusable. A caller
/// that gets one has nothing to retry: the process cannot serve, and the
/// message is what the operator needs.
pub fn preflight<E: EnvSource + ?Sized>(env: &E) -> Result<BootConfig, Refusal> {
    crate::config::ConfigBuilder::new(env).build()?.preflight()
}

pub(crate) fn resolved<E: EnvSource + ?Sized>(
    env: &E,
    api_pool: &garde::Valid<afd_db::config::PoolSettings>,
    runtime: RuntimeSettings,
) -> Result<BootConfig, Refusal> {
    let mut faults = Vec::new();
    let readings = read_every_knob(env, &mut faults, api_pool, &runtime);
    readings.admit(env, faults, runtime)
}

/// Every boot knob as read, each still holding its own absence.
///
/// Gathered whole before any of it is judged, so a refusal can name every
/// fault at once. Faults are pushed in the order [`read_every_knob`] reads,
/// which is the order an operator sees them in.
struct Readings {
    api_pool: Option<PoolConfig>,
    bus: Option<afd_bus::nats::Config>,
    kek: Option<Kek>,
    sse_max_streams: usize,
    runner_wake: Option<afd_bus::wake::Wake>,
    frame_memory: Option<af_stream::MemoryLimits>,
    runner_listener: Option<runner_listener::RunnerListenerConfig>,
    posthog_host: Option<Box<str>>,
    otlp: Option<OtlpConfig>,
    slack_api_url: Option<Box<str>>,
    dashboard: Option<Dashboard>,
    deployment: Box<str>,
    identity: Option<IdentityConfig>,
    platform_admin_workspace: Option<Uuid7>,
    checkpoint_storage:
        Option<garde::Valid<afd_fleet::durable_task::storage::CheckpointStorageConfig>>,
}

/// Reads every knob in fault order, pushing a fault for each one that is
/// unset where required or set and unusable.
fn read_every_knob<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
    budget: &garde::Valid<afd_db::config::PoolSettings>,
    runtime: &RuntimeSettings,
) -> Readings {
    let (api_pool, bus) = datastores(env, faults, budget);
    let kek = read_kek(env, faults);
    let optional_url =
        |knob: &str, fallback: &str| optional(env, knob).unwrap_or_else(|| fallback.into());
    let sse_max_streams = read::sse_max_streams(env, faults);
    let runner_wake = read::runner_wake(
        env,
        faults,
        runtime.operations.tuning.default_wake_queue_size,
    );
    let frame_memory = read::frame_memory(env, faults);
    let runner_listener = runner_listener::read(env, faults);
    let posthog_host = optional(env, POSTHOG_HOST_KNOB);
    let otlp = otlp::otlp(
        env,
        faults,
        runtime
            .operations
            .telemetry
            .export_timeout_seconds
            .map(std::time::Duration::from_secs),
    );
    let slack_api_url = read::slack_api_url(env, faults);
    let dashboard = read::dashboard(&optional_url(APP_URL_KNOB, APP_URL_DEFAULT), faults);
    let deployment = read::deployment(optional_url(API_URL_KNOB, API_URL_DEFAULT), faults);
    let identity = identity(env, faults);
    let platform_admin_workspace = read::platform_admin_workspace(env, faults);
    let checkpoint_storage = checkpoint::read(env, faults, platform_admin_workspace.as_ref());
    Readings {
        api_pool,
        bus,
        kek,
        sse_max_streams,
        runner_wake,
        frame_memory,
        runner_listener,
        posthog_host,
        otlp,
        slack_api_url,
        dashboard,
        deployment,
        identity,
        platform_admin_workspace,
        checkpoint_storage,
    }
}

/// The API role's Postgres and the event bus, each a fault when unset or
/// unusable.
fn datastores<E: EnvSource + ?Sized>(
    env: &E,
    faults: &mut Vec<Fault>,
    budget: &garde::Valid<afd_db::config::PoolSettings>,
) -> (Option<PoolConfig>, Option<afd_bus::nats::Config>) {
    let database_knob = DbRole::Api.url_knob();
    let api_pool = classify(
        faults,
        is_set(env, database_knob),
        database_knob,
        WHY_DATABASE,
        PoolConfig::configured(env, DbRole::Api, budget),
    );

    let bus = classify(
        faults,
        is_set(env, afd_bus::nats::URL_ENV),
        afd_bus::nats::URL_ENV,
        WHY_NATS,
        afd_bus::nats::Config::from_env(env),
    );
    (api_pool, bus)
}

impl Readings {
    /// The boot configuration, when every required knob read and no fault was
    /// pushed; otherwise a refusal naming every fault.
    fn admit<E: EnvSource + ?Sized>(
        self,
        env: &E,
        faults: Vec<Fault>,
        runtime: RuntimeSettings,
    ) -> Result<BootConfig, Refusal> {
        let telemetry = runtime.operations.telemetry;
        match self {
            Self {
                api_pool: Some(api_pool),
                bus: Some(bus),
                kek: Some(kek),
                identity: Some(identity),
                dashboard: Some(dashboard),
                runner_wake: Some(runner_wake),
                frame_memory: Some(frame_memory),
                runner_listener: Some(runner_listener),
                sse_max_streams,
                posthog_host,
                otlp,
                slack_api_url,
                deployment,
                platform_admin_workspace,
                checkpoint_storage,
            } if faults.is_empty() => Ok(BootConfig {
                runtime,
                api_pool,
                bus,
                kek,
                app_url: dashboard,
                api_url: deployment,
                identity,
                platform_admin_workspace,
                checkpoint_storage,
                slack_api_url,
                identity_webhook_secret: optional_secret(env, IDENTITY_WEBHOOK_SECRET_KNOB),
                sse_max_streams,
                runner_wake,
                frame_memory,
                runner_listener,
                posthog_host,
                otlp: otlp.map(|config| config.with_pipeline(&telemetry)),
                #[cfg(feature = "test-util")]
                exchanger: None,
                #[cfg(feature = "test-util")]
                connector_endpoint: None,
                #[cfg(feature = "test-util")]
                web_clients: None,
                #[cfg(feature = "test-util")]
                github_client: None,
                #[cfg(feature = "test-util")]
                identity_timing: None,
            }),
            // Anything else: a knob that is missing or unusable, the identity
            // provider included. Every one of them has already pushed its own
            // fault, so the refusal names them all rather than the first.
            _refused => Err(Refusal::new(faults)),
        }
    }
}

/// Keep optional secret configuration guarded even on a later validation failure.
fn optional_secret<E: EnvSource + ?Sized>(
    source: &E,
    knob: &str,
) -> Option<af_crypto::secret::SecretString> {
    let value = af_crypto::secret::SecretString::new(source.get(knob)?);
    let trimmed = value.expose().trim();
    (!trimmed.is_empty()).then(|| af_crypto::secret::SecretString::new(trimmed.to_owned()))
}
