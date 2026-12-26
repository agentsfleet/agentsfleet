//! The supervisor: the trusted half of the runner, outside every sandbox.
//!
//! It speaks the runner verbs through [`af_wire`] and keeps every duty the
//! daemon relies on — the worker pool, renewal, the report retained in memory
//! until acknowledged, the bounded activity sender, memory
//! load and fenced push, native instructions and the capability report
//! (`docs/architecture/runner_protocol.md`). Model keys live
//! only here; no sandbox ever holds one. The boot sweep of what a crashed
//! runner's sandboxes left is the engine's, built on [`StorageHome::sandboxes`].
//!
//! # Shape
//!
//! `client` is the one seam to the daemon, a trait a test fakes with a
//! closure. Each duty is its own module over that seam, and [`run`] composes
//! them: the heartbeat and the worker pool side by side until
//! shutdown. No state is shared behind a lock: the
//! heartbeat publishes its assignment on a watch channel, a coordinator task
//! owns which fleet is busy, each run is one task that owns its sandbox, and
//! the stop signals are cancellation tokens.
//!
//! # What the binary composes
//!
//! [`boot`], then [`run`] with an engine whose base is
//! [`StorageHome::sandboxes`], so the engine's boot sweep finds what a crashed
//! runner left. [`capability::probe_answer`] is the `probe` command's answer.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

pub mod capability;
pub mod config;
pub mod error;
pub mod staging;
pub mod workspace_clone;

mod activity;
mod browser;
mod client;
mod credentials;
mod downlink;
mod egress;
mod halt;
mod identity;
mod memory;
mod parks;
mod records;
mod recovery;
mod renew;
mod report;
mod run_loop;
mod shutdown;
mod storage_home;
mod turns;
mod uplink;
mod verbs;
mod worker_pool;

#[cfg(test)]
mod test_support;
#[cfg(any(test, feature = "test-util"))]
pub mod test_util;

#[cfg(test)]
mod run_telemetry_tests;

use std::sync::Arc;

use af_core::clock::{Clock, SystemClock};
use af_core::env::EnvSource;
use af_egress::SystemResolver;
use afr_agent::AgentEngine;
use afr_engine::{Engine, HostProbe, Limits};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub use self::client::ControlPlane;
pub use self::config::Config;
pub use self::error::{Error, Result};
pub use self::storage_home::StorageHome;

use self::client::HttpRunnerApi;
use self::downlink::policy::{Assignment, Heartbeat};
use self::halt::Halt;
use self::identity::Whoami;
use self::parks::Parks;
use self::run_loop::Lessee;
use self::workspace_clone::Mirrors;

/// Everything a runner process is made of.
#[derive(Debug)]
pub(crate) struct Runner {
    /// The daemon.
    pub(crate) plane: ControlPlane,
    pub(crate) downlink: downlink::Downlink,
    pub(crate) assignments: tokio::sync::mpsc::UnboundedReceiver<downlink::Assigned>,
    /// The storage root.
    pub(crate) home: StorageHome,
    /// Builds each run's sandbox.
    pub(crate) engine: Box<dyn Engine>,
    /// Runs each run's turn.
    pub(crate) agent: Box<dyn AgentEngine>,
    /// What this host's kernel can enforce, probed at boot.
    pub(crate) probe: HostProbe,
    /// What every sandbox enforces.
    pub(crate) limits: Limits,
    /// How long a resumed parked sandbox's guest agent has to answer.
    pub(crate) park_resume_timeout: std::time::Duration,
    /// How long accepted work and memory-only delivery get to finish on shutdown.
    pub(crate) shutdown_grace: std::time::Duration,
    /// Best-effort build-cache tier settings for durable-task captures.
    pub(crate) build_cache: af_wire::durable_task::BuildCacheSettings,
    /// The wall clock run deadlines are read against.
    pub(crate) clock: Arc<dyn Clock>,
}

/// Reads the configuration from `env` and opens its storage home.
///
/// # Errors
/// A configuration that is missing or malformed, or a storage root that
/// cannot be made.
pub fn boot(env: &impl EnvSource) -> Result<(Config, StorageHome)> {
    let config = Config::from_env(env)?;
    let home = StorageHome::open(config.storage_home())?;
    Ok((config, home))
}

/// Reads the configuration from `env` and prepares storage directories without
/// sweeping staging (call [`StorageHome::sweep_staging`] after acquiring host ownership).
///
/// # Errors
/// A configuration that is missing or malformed, or a storage root that
/// cannot be made.
pub fn boot_without_sweep(env: &impl EnvSource) -> Result<(Config, StorageHome)> {
    let config = Config::from_env(env)?;
    let home = StorageHome::prepare(config.storage_home())?;
    Ok((config, home))
}

/// Runs the supervisor against the configured daemon until `shutdown` or stop.
///
/// Retains accepted work and memory-only delivery for 275 seconds on shutdown.
///
/// # Errors
/// A client that cannot be built, or a daemon that refused this runner's token.
pub async fn run(
    config: &Config,
    home: StorageHome,
    engine: Box<dyn Engine>,
    agent: Box<dyn AgentEngine>,
    probe: HostProbe,
    shutdown: CancellationToken,
) -> Result<()> {
    Box::pin(serve(
        compose(config, home, engine, agent, probe)?,
        shutdown,
    ))
    .await
}

/// [`run`], fetching every bound repository from `origin`, which ends in `/`,
/// rather than from GitHub: the daemon's integration lane serves its fixture
/// repositories over `file://`.
///
/// # Errors
/// As [`run`].
#[cfg(feature = "test-util")]
pub async fn run_fetching_from(
    config: &Config,
    home: StorageHome,
    engine: Box<dyn Engine>,
    agent: Box<dyn AgentEngine>,
    probe: HostProbe,
    origin: &str,
    shutdown: CancellationToken,
) -> Result<()> {
    let runner = compose(config, home, engine, agent, probe)?;
    Box::pin(serve_from_with(runner, Some(origin), None, shutdown)).await
}

/// [`run_fetching_from`], routing presigned checkpoint transfers through
/// `transfers` (for end-to-end suites pinned to a local HTTPS object store).
///
/// # Errors
/// As [`run`].
#[cfg(feature = "test-util")]
pub async fn run_fetching_with_transfers(
    config: &Config,
    home: StorageHome,
    engine: Box<dyn Engine>,
    agent: Box<dyn AgentEngine>,
    probe: HostProbe,
    boundary: (&str, reqwest::Client),
    shutdown: CancellationToken,
) -> Result<()> {
    let (origin, transfers) = boundary;
    let runner = compose(config, home, engine, agent, probe)?;
    Box::pin(serve_from_with(
        runner,
        Some(origin),
        Some(recovery::Transfers::with_client(transfers)),
        shutdown,
    ))
    .await
}

/// The runner a configuration, a storage home and the host's parts make.
fn compose(
    config: &Config,
    home: StorageHome,
    engine: Box<dyn Engine>,
    agent: Box<dyn AgentEngine>,
    probe: HostProbe,
) -> Result<Runner> {
    let (stream, downlink, assignments) = downlink::Downlink::new(config)?;
    Ok(Runner {
        plane: ControlPlane::new(Box::new(HttpRunnerApi::new(config)?), stream)
            .with_runtime(config.runtime())
            .with_tuning(config.tuning()),
        downlink,
        assignments,
        home,
        engine,
        agent,
        probe,
        limits: config.tuning().limits,
        park_resume_timeout: config.tuning().park_resume_timeout,
        shutdown_grace: config.tuning().shutdown_grace,
        build_cache: config.build_cache().clone(),
        clock: Arc::new(SystemClock),
    })
}

/// Runs a composed supervisor until `shutdown`, or until the daemon says stop.
pub(crate) async fn serve(runner: Runner, shutdown: CancellationToken) -> Result<()> {
    Box::pin(serve_from_with(runner, None, None, shutdown)).await
}

/// [`serve`], with an optional test mirror `origin` override and optional
/// custom presigned-transfer HTTP client.
async fn serve_from_with(
    runner: Runner,
    origin: Option<&str>,
    transfers: Option<recovery::Transfers>,
    shutdown: CancellationToken,
) -> Result<()> {
    let sandboxes = runner.home.sandboxes();
    let probe = runner.probe.clone();
    let shutdown_grace = runner.shutdown_grace;
    let (downlink, assignments, lessee) = build_lessee(runner, origin, transfers, shutdown)?;
    let serving = serve_composed(
        Arc::clone(&lessee),
        downlink,
        assignments,
        (&probe, &sandboxes),
        shutdown_grace,
    );
    tokio::select! {
        result = Box::pin(serving) => result,
        never = Box::pin(run_loop::delivery::worker::serve(&lessee)) => match never {},
    }
}

type BuiltLessee = (
    downlink::Downlink,
    tokio::sync::mpsc::UnboundedReceiver<downlink::Assigned>,
    Arc<Lessee>,
);

fn build_lessee(
    runner: Runner,
    origin: Option<&str>,
    transfers: Option<recovery::Transfers>,
    shutdown: CancellationToken,
) -> Result<BuiltLessee> {
    #[cfg_attr(not(feature = "test-util"), expect(unused_mut))]
    let mut recovery = recovery::RecoveryResources::configured(runner.plane.runtime)?
        .with_build_cache(runner.build_cache);
    #[cfg(feature = "test-util")]
    if let Some(client) = transfers {
        recovery = recovery.with_transfers(client);
    }
    #[cfg(not(feature = "test-util"))]
    let _unused = transfers;
    let mirrors = origin.map_or_else(
        || Mirrors::shipped(runner.home.mirrors()),
        |override_origin| Mirrors::new(runner.home.mirrors(), override_origin),
    );
    let lessee = Arc::new(Lessee {
        plane: runner.plane,
        engine: runner.engine,
        resolver: Box::new(SystemResolver),
        agent: runner.agent,
        mirrors,
        deliveries: tokio::sync::Notify::new(),
        staging: runner.home.staging(),
        limits: runner.limits,
        park_resume_timeout: runner.park_resume_timeout,
        parks: Parks::start(Arc::clone(&runner.clock)),
        clock: runner.clock,
        halt: Halt::new(shutdown),
        whoami: Whoami::default(),
        recovery,
    });
    Ok((runner.downlink, runner.assignments, lessee))
}

async fn serve_composed(
    lessee: Arc<Lessee>,
    downlink: downlink::Downlink,
    assignments: tokio::sync::mpsc::UnboundedReceiver<downlink::Assigned>,
    (probe, sandboxes): (&HostProbe, &std::path::Path),
    shutdown_grace: std::time::Duration,
) -> Result<()> {
    let (assignment, watching) = watch::channel(Assignment::initial());
    let drained = CancellationToken::new();
    let heartbeat = Heartbeat::new(
        &lessee.plane,
        probe,
        lessee.engine.capabilities(),
        &lessee.parks,
        sandboxes,
    )
    .with_sandboxes_max(lessee.engine.admission_bound().map(|b| b.sandboxes_max))
    .keep_beating_until(&assignment, &lessee.halt, &drained);
    let pool = worker_pool::serve(Arc::clone(&lessee), watching, assignments);
    let duties = shutdown::finish(&lessee.halt, shutdown_grace, async {
        tokio::join!(heartbeat, async {
            pool.await;
            drained.cancel();
        });
    });
    tokio::pin!(duties);
    // The connection remains available while accepted workers finish and their reports settle.
    let session_stop = CancellationToken::new();
    let session_halt = Halt::new(session_stop.clone());
    let mut connection = Box::pin(downlink.run(&session_halt));
    let result = tokio::select! {
        result = &mut connection => {
            lessee.halt.stop();
            duties.await;
            result
        }
        () = &mut duties => {
            session_stop.cancel();
            connection.await
        }
    };
    lessee.parks.shutdown().await;
    result?;
    if lessee.halt.token_refused() {
        return Err(error::token_refused());
    }
    Ok(())
}

/// `len` as the wire's byte count; supported hosts have pointers no wider than 64 bits.
pub(crate) fn byte_count(len: usize) -> u64 {
    len as u64
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(all(test, feature = "test-util"))]
mod native_flow_tests;
