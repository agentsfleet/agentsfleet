//! What boot opens, and what it starts beside it.
//!
//! Split from `serve` on the same line `exporting` was: boot's job is to open
//! things and hand them on, and these are the pools, the plane and the
//! background workers it opens. `serve` keeps the sequence; this keeps what
//! each step in it constructs.

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_observability::Analytics;
use afd_db::Db;

use super::clients::Clients;
use super::optional::{announce_identity, open_analytics};
use crate::error::BootFailure;
use crate::plane::Shared;
use crate::preflight::BootConfig;
use crate::supervisor::Supervisor;

pub(super) struct Runtime {
    pub(super) database: Db,
    /// The live-stream surface, kept beside the plane it was moved into.
    ///
    /// A `Live` is two handles, so this is the same ceiling the routes admit
    /// against — which is the point: a gauge reading a different value from
    /// the one that decides admission would report a number no shed agrees
    /// with.
    pub(super) live: afd_sse::Live,
    pub(super) plane: Shared,
    pub(super) bus: afd_bus::Handle,
    /// The same key the plane seals with. The outbound worker opens its own
    /// grant store over it, so boot hands one key to both rather than reading
    /// the knob twice.
    pub(super) kek: Arc<Kek>,
    /// Shared credential broker for outbound OAuth / GitHub App minting (`M269_002`).
    pub(super) broker: Arc<afd_credential::credential::Broker>,
    /// The answer-delivery worker's own pool, built with the plane's before
    /// anything was spawned.
    pub(super) outbound_client: reqwest::Client,
    /// Product analytics resolved once post-database from the `analytics-posthog` system vault bag.
    pub(super) analytics: Analytics,
}

mod plane;

pub(super) async fn open_runtime(config: &BootConfig) -> Result<Runtime, BootFailure> {
    let clients = open_clients(config)?;
    let database = open_database(config).await?;
    verify_configured_system_workspace(&database, config).await?;
    let identity = open_identity(config, &database).await?;
    announce_identity(&identity.capabilities);
    let kek = Arc::new(config.kek().clone());
    let vault = afd_vault::Vault::new(database.clone(), Arc::clone(&kek), Entropy::new());
    let analytics = open_analytics(
        &vault,
        config.platform_admin_workspace(),
        config.posthog_host(),
    )
    .await;
    let broker = open_broker(config, &database, &kek, clients.broker).await;
    let bus = afd_bus::nats::connect(config.bus()).await?;
    afd_bus::announce_boot(&bus).await;
    let live = live_over(&bus, config.sse_max_streams());
    let observed = live.clone();
    let plane = plane::build(plane::Inputs {
        config,
        analytics: &analytics,
        database: &database,
        bus: &bus,
        kek: &kek,
        identity,
        broker: Arc::clone(&broker),
        live,
        storage_client: clients.storage,
        vendor_client: clients.plane,
        memory_client: clients.memory,
    });
    #[cfg(feature = "test-util")]
    let plane = plane
        .with_connector_endpoint(config.connector_endpoint())
        .with_web_clients(config.web_clients.as_deref().cloned());
    Ok(Runtime {
        database,
        live: observed,
        plane: Arc::new(plane),
        bus,
        kek,
        broker,
        outbound_client: clients.outbound,
        analytics,
    })
}

async fn open_identity(
    config: &BootConfig,
    database: &Db,
) -> Result<crate::identity::ResolvedIdentity, BootFailure> {
    #[cfg(feature = "test-util")]
    let identity_timing = config
        .identity_timing
        .unwrap_or_else(|| config.runtime.operations.tuning.identity());
    #[cfg(not(feature = "test-util"))]
    let identity_timing = config.runtime.operations.tuning.identity();
    crate::identity::resolve_for_boot(config.identity(), identity_timing, database, Entropy::new())
        .await
}

/// Open HTTP client pools before sockets or database connections open.
fn open_clients(config: &BootConfig) -> Result<Clients, BootFailure> {
    let mem = &config.runtime.operations.hybrid_memory;
    let memory_timeout = mem.ingest_timeout().max(mem.recall_timeout());
    let clients = Clients::open(memory_timeout)?;
    #[cfg(feature = "test-util")]
    let clients = Clients {
        storage: config.github_client.clone().unwrap_or(clients.storage),
        ..clients
    };
    Ok(clients)
}

/// The live-stream surface over the bus boot connected.
///
/// It always carries a bus: an unreachable one refuses boot as
/// `UZ-STARTUP-004` before the router exists.
fn live_over(bus: &afd_bus::Handle, max_streams: usize) -> afd_sse::Live {
    afd_sse::Live::new(bus.clone(), afd_sse::StreamLimit::new(max_streams))
}

/// The database, warmed.
async fn open_database(config: &BootConfig) -> Result<Db, BootFailure> {
    let database = Db::connect(config.api_pool()).await?;
    // Before the router exists, so the first request finds live connections
    // instead of paying a handshake inside an acquire budget sized for a wait.
    // sqlx does not do this itself: it bootstraps `min_connections` only when
    // `idle_timeout` and `max_lifetime` are both unset, and the pool pins
    // both. `warm` reports its shortfall through `pool_warm_incomplete`.
    database.warm().await;
    Ok(database)
}

async fn verify_configured_system_workspace(
    database: &Db,
    config: &BootConfig,
) -> Result<(), BootFailure> {
    if let Some(system_workspace) = config.platform_admin_workspace() {
        verify_system_workspace(database, system_workspace).await?;
    }
    Ok(())
}

/// Refuses boot when the configured system workspace holds any fleet or an
/// active platform model default sources from another workspace.
async fn verify_system_workspace(
    database: &Db,
    system_workspace: &af_core::id::Uuid7,
) -> Result<(), BootFailure> {
    let page = afd_fleet_lifecycle::Fleets::new(database.clone())
        .page(system_workspace, None, 1)
        .await
        .map_err(BootFailure::SystemWorkspaceFleets)?;
    if !page.rows.is_empty() {
        return Err(BootFailure::SystemWorkspace {
            reason: format!(
                "system workspace {system_workspace} holds at least one fleet; \
                 point PLATFORM_ADMIN_WORKSPACE_ID at a dedicated fleetless workspace"
            ),
        });
    }
    let defaults = afd_admin::PlatformKeys::new(database.clone())
        .list()
        .await
        .map_err(BootFailure::SystemWorkspaceDefaults)?;
    if let Some(foreign) = defaults
        .iter()
        .find(|row| row.active && &row.source_workspace_id != system_workspace)
    {
        return Err(BootFailure::SystemWorkspace {
            reason: format!(
                "active platform default '{}' sources from workspace {} instead of system workspace {system_workspace}",
                foreign.provider, foreign.source_workspace_id
            ),
        });
    }
    Ok(())
}

/// The credential broker, minting through the platform admin workspace's
/// vault when one is set.
async fn open_broker(
    config: &BootConfig,
    database: &Db,
    kek: &Arc<Kek>,
    client: reqwest::Client,
) -> Arc<afd_credential::credential::Broker> {
    let broker = crate::credentials::resolve(
        &afd_vault::Vault::new(database.clone(), Arc::clone(kek), Entropy::new()),
        config.platform_admin_workspace(),
        client,
        config.runtime.operations.tuning.minting(),
    )
    .await;
    #[cfg(feature = "test-util")]
    let broker = config
        .exchanger()
        .map_or(broker, crate::credentials::with_exchanger);
    broker
}

/// The secret signup deliveries are verified against.
///
/// Fail-closed: a deployment that named no secret refuses every signup
/// delivery rather than trusting an unverified one to open an account.
fn identity_webhook_secret(config: &BootConfig) -> Option<af_crypto::secret::SecretBytes> {
    config
        .identity_webhook_secret()
        .map(|secret| af_crypto::secret::SecretBytes::new(secret.expose().as_bytes().to_vec()))
}

/// Deployment origins and public CLI OAuth discovery payload.
fn login_config(config: &BootConfig) -> crate::plane::LoginConfig {
    let cli_oauth = config.identity().client_id.as_ref().map(|client_id| {
        afd_api_tenant::services::CliOAuthConfig {
            issuer: config.identity().issuer.clone(),
            client_id: client_id.clone(),
            app_url: config.app_url().as_str().trim_end_matches('/').into(),
        }
    });
    crate::plane::LoginConfig {
        cli_oauth,
        mcp: config.identity().mcp.clone(),
        app_url: config.app_url().clone(),
        api_url: config.api_url().into(),
    }
}

/// # Errors
/// The answer-delivery worker's ping subscription would not open.
pub(super) async fn spawn_background(
    supervisor: &mut Supervisor,
    config: &BootConfig,
    database: &Db,
    kek: &Arc<Kek>,
    broker: Option<Arc<afd_credential::credential::Broker>>,
    bus: afd_bus::Handle,
    outbound_client: reqwest::Client,
) -> Result<(), BootFailure> {
    let outbound_bus = bus.clone();
    supervisor.spawn(crate::BUS_SHUTDOWN, async move |token| {
        token.cancelled().await;
        if let Err(error) = bus.shutdown().await {
            let (event, error_code, reason) = (
                &"notification_bus_shutdown_failed",
                error.code().as_str(),
                error.reason(),
            );
            tracing::warn!(event, error_code, reason);
        }
    });
    // The connector answer-delivery worker. It claims from
    // Postgres and is pinged over the bus — see `crate::outbound`. It opens its
    // own grant store over the SAME key the plane seals with, which is why the
    // KEK arrives shared rather than rebuilt here.
    crate::outbound::spawn(
        supervisor,
        database,
        outbound_bus,
        afd_vault::Vault::new(database.clone(), Arc::clone(kek), Entropy::new()),
        broker,
        outbound_client,
        config.slack_api_base().to_owned(),
        &config.runtime.operations,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
