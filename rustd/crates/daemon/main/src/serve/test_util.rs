//! Explicit vendor boundaries for daemon integration tests.

use std::sync::Arc;

use af_core::env::EnvSource;
use afd_credential::credential::Exchanger;

use super::{BootFailure, Booted, open, preflight};
use crate::supervisor::Supervisor;

/// The bound on the daemon's own storage and GitHub client.
pub const CLIENT_TIMEOUT: std::time::Duration = super::guarded::TIMEOUT;

/// Boots real admission and routing while connector calls stay on a local vendor.
///
/// # Errors
/// As [`super::boot_with_exchanger`]. This exists only with `test-util`.
pub async fn boot_with_connector_boundary<E: EnvSource + Sync + ?Sized>(
    env: &E,
    port: u16,
    supervisor: &mut Supervisor,
    exchanger: Arc<dyn Exchanger>,
    endpoint: String,
) -> Result<Booted, BootFailure> {
    let config = preflight(env)?
        .with_exchanger(exchanger)
        .with_connector_endpoint(endpoint);
    open(config, port, supervisor).await
}

/// Boots the real web verbs with the supplied vendor clients.
///
/// # Errors
/// As [`super::boot`].
pub async fn boot_with_web_clients<E: EnvSource + Sync + ?Sized>(
    env: &E,
    port: u16,
    supervisor: &mut Supervisor,
    clients: (af_providers::web::Parallel, af_providers::web::Exa),
) -> Result<Booted, BootFailure> {
    let mut config = preflight(env)?;
    config.web_clients = Some(Box::new(clients));
    open(config, port, supervisor).await
}

/// Boots minting through `exchanger`, with `github` carrying GitHub's calls.
///
/// # Errors
/// As [`super::boot_with_exchanger`]. This exists only with `test-util`.
pub async fn boot_with_github_client<E: EnvSource + Sync + ?Sized>(
    env: &E,
    port: u16,
    supervisor: &mut Supervisor,
    exchanger: Arc<dyn Exchanger>,
    github: reqwest::Client,
) -> Result<Booted, BootFailure> {
    let mut config = preflight(env)?.with_exchanger(exchanger);
    config.github_client = Some(github);
    open(config, port, supervisor).await
}

/// Boots the daemon with test-controlled JWKS cache and refresh timing.
///
/// # Errors
/// As [`super::boot`]. This exists only with `test-util`.
pub async fn boot_with_identity_timing<E: EnvSource + Sync + ?Sized>(
    env: &E,
    port: u16,
    supervisor: &mut Supervisor,
    timing: crate::identity::Timing,
) -> Result<Booted, BootFailure> {
    let mut config = preflight(env)?;
    config.identity_timing = Some(timing);
    open(config, port, supervisor).await
}
