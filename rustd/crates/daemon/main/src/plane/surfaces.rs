//! The serving plane's configured surfaces: outbound (schedules, connectors,
//! interjector) and device-flow login.

use std::sync::Arc;

use af_crypto::secret::Kek;
use afd_db::Db;
use afd_turns::Turns;

use super::config::LoginConfig;
use super::{config, platform};

/// What the plane drives outbound: native PostgreSQL schedules, the connect
/// flow, and the interim message poster.
#[derive(Debug)]
pub(super) struct Outbound {
    pub(super) schedules: afd_http::services::SchedulePlane,
    pub(super) connectors: afd_connector::Connectors,
    pub(super) interjector: afd_outbound::Interjector,
}

/// What [`outbound`] consumes, moved out of the plane's parts whole.
#[derive(Debug)]
pub(super) struct OutboundParts {
    pub(super) platform_admin: Option<af_core::id::Uuid7>,
    pub(super) bus: afd_bus::Handle,
    pub(super) schedule_caps: afd_cron::ScheduleCaps,
    pub(super) turns: Turns,
    pub(super) vendor_client: reqwest::Client,
    pub(super) slack_api_base: String,
    pub(super) tuning: crate::config::tuning::Tuning,
}

/// Builds the outbound family.
pub(super) fn outbound(database: &Db, kek: &Arc<Kek>, parts: OutboundParts) -> Outbound {
    let OutboundParts {
        platform_admin,
        bus,
        schedule_caps,
        turns,
        vendor_client,
        slack_api_base,
        tuning,
    } = parts;
    let notices = turns.notices();
    let schedules = config::schedule_plane(database, bus, schedule_caps, turns);
    let interjector = platform::interjector(
        database,
        kek,
        vendor_client.clone(),
        slack_api_base,
        tuning.slack_deadlines(),
    );
    let connectors =
        platform::connect_flow(database, kek, &notices, vendor_client, tuning.connect())
            .with_platform_admin(platform_admin);
    Outbound {
        schedules,
        connectors,
        interjector,
    }
}

/// Public CLI OAuth discovery payload and deployment origins.
#[derive(Debug)]
pub(super) struct Login {
    pub(super) cli_oauth: Option<afd_api_tenant::services::CliOAuthConfig>,
    pub(super) app_url: afd_connector::Dashboard,
    pub(super) api_url: Box<str>,
}

/// Builds the deployment origin and CLI OAuth discovery surface.
pub(super) fn login(login: LoginConfig) -> Login {
    Login {
        cli_oauth: login.cli_oauth,
        app_url: login.app_url,
        api_url: login.api_url,
    }
}
