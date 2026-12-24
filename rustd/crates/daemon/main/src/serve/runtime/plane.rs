//! Assemble request services after boot has opened their shared dependencies.

use super::{identity_webhook_secret, login_config};
use crate::{identity::ResolvedIdentity, plane::ServingPlane, preflight::BootConfig};
use af_crypto::secret::Kek;
use af_observability::Analytics;
use afd_db::Db;
use afd_sse::Live;
use std::sync::Arc;

pub(super) struct Inputs<'a> {
    pub(super) config: &'a BootConfig,
    pub(super) analytics: &'a Analytics,
    pub(super) database: &'a Db,
    pub(super) bus: &'a afd_bus::Handle,
    pub(super) kek: &'a Arc<Kek>,
    pub(super) identity: ResolvedIdentity,
    pub(super) broker: Arc<afd_credential::credential::Broker>,
    pub(super) live: Live,
    pub(super) storage_client: reqwest::Client,
    pub(super) vendor_client: reqwest::Client,
    pub(super) memory_client: reqwest::Client,
}

pub(super) fn build(inputs: Inputs<'_>) -> ServingPlane {
    let Inputs {
        config,
        analytics,
        database,
        bus,
        kek,
        identity,
        broker,
        live,
        storage_client,
        vendor_client,
        memory_client,
    } = inputs;
    ServingPlane::new(crate::plane::PlaneParts {
        runtime: config.runtime.clone(),
        storage_client,
        database: database.clone(),
        bus: bus.clone(),
        runner_wake: config.runner_wake().clone(),
        frame_memory: config.frame_memory(),
        kek: Arc::clone(kek),
        capabilities: identity.capabilities,
        signup_writeback: identity.signup_writeback,
        sessions: identity.sessions,
        api_keys: identity.api_keys,
        directory: identity.directory.unwrap_or_else(|| {
            crate::identity::Directory::Clerk(afd_state::Credentials::new(database.clone()))
        }),
        platform_admin_workspace: config.platform_admin_workspace().cloned(),
        checkpoint_storage: config.checkpoint_storage().cloned(),
        identity_webhook_secret: identity_webhook_secret(config),
        broker,
        live,
        analytics: analytics.clone(),
        slack_api_base: config.slack_api_base().to_owned(),
        vendor_client,
        memory_client,
        login: login_config(config),
    })
}
