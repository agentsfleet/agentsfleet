//! A corpus scenario: a first-party fleet's rows in a booted daemon.
//!
//! Where `e2e::scenario` seeds a bare fleet, this seeds the fleet a corpus
//! scenario runs as: its row, its network, and the GitHub and secret grants a
//! person's approvals leave behind. The credentials those grants name are
//! sealed into the vault first.
//!
//! The daemon boots through `boot_with_exchanger`, so a GitHub mint runs the
//! grant check, the vault read and the broker, and only the token endpoint is
//! this file's [`MintedToken`]. The result is an ordinary [`Scenario`]: every
//! reader in `e2e_reads` and every tenant helper works on it unchanged.
//!
//! The rows a scenario stands on live in [`seed`]; the installed fleet and the
//! runner that runs it live in [`fleet`].
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

mod fleet;
mod seed;
pub(crate) mod slack;

use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_credential::credential::{Ask, Exchanger, Minted, Outcome};
use afd_credential::secrets::connector::Connector;
use agentsfleetd::serve::{
    Booted, boot_with_connector_boundary, boot_with_exchanger, boot_with_github_client,
};
use agentsfleetd::supervisor::Supervisor;
use jiff::Timestamp;
use serde_json::Value;

use self::fleet::{enrol, install};
use self::seed::{fresh_installation, github_handle, seed_install, seed_workspace};
pub(crate) use self::seed::{seal, seal_kind};
use crate::e2e::{
    DATABASE_LANE_KNOB, EPHEMERAL, SCENARIOS, Scenario, daemon_environment, lane, unique_ids,
};
use crate::e2e_db::scenario_database;
use crate::e2e_event::enqueue_body;
use crate::e2e_seed::{DEEP_POOL, seed_model_rate, seed_platform_default, seed_wallet};
use crate::e2e_seed_keys::seed_provider_key;
use agentsfleetd::test_util::install_subscriber;

/// The token every GitHub mint answers with. A suite asserts it reached the
/// upstream in `Authorization` and nowhere the model could read it.
pub(crate) const MINTED_TOKEN: &str = "ghs_fixture_minted_installation_token";

/// How long a minted token lives: an hour, as GitHub's installation tokens do.
const TOKEN_LIFETIME: std::time::Duration = std::time::Duration::from_hours(1);

/// GitHub's token endpoint, as the lane stands it in.
#[derive(Debug)]
pub(crate) struct MintedToken;

impl Exchanger for MintedToken {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn Connector,
        _ask: Ask<'a>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        let expires_at = af_core::clock::after(af_core::clock::now(), TOKEN_LIFETIME);
        Box::pin(std::future::ready(Outcome::Ok(Minted {
            token: MINTED_TOKEN.to_owned().into(),
            expires_at,
            rotated_refresh_token: None,
            edits_workflows: false,
        })))
    }
}

/// One static credential a corpus fleet holds: its vault name and its fields.
pub(crate) struct Secret {
    pub(crate) name: &'static str,
    pub(crate) body: Value,
}

/// Boots a daemon, installs the corpus fleet named `fleet_name` with `secrets`
/// and the GitHub handle sealed beside them, enrols a runner, and puts one
/// steer in its turns ledger.
///
/// A steer for every fleet, webhook-triggered ones included: the pull path
/// runs any event type it can name, and the scripted model, not the event
/// body, decides what each run reads. `provider_base` points the identity
/// provider at a suite's listener, for one that reads through tenant routes.
pub(crate) async fn install_definition(
    supervisor: &mut Supervisor,
    fleet_name: &str,
    secrets: &[Secret],
    provider_base: Option<&str>,
) -> Scenario {
    install_with(supervisor, fleet_name, secrets, provider_base, &[], None).await
}

/// Installs the accepted setup with a producer channel and daemon-local vendor boundary.
pub(super) async fn install_with(
    supervisor: &mut Supervisor,
    fleet_name: &str,
    secrets: &[Secret],
    provider_base: Option<&str>,
    extra: &[(&str, &str)],
    channel: Option<&str>,
) -> Scenario {
    install_subscriber();
    let exclusive = SCENARIOS.lock().await;
    let booted = boot_minting(supervisor, provider_base, extra).await;
    install_on(
        booted,
        exclusive,
        (fleet_name, secrets, channel),
        crate::e2e::REQUEST_JSON,
    )
    .await
}

/// [`install_with`], on a daemon whose GitHub and checkpoint storage calls go
/// through `github`, a client pinned to a local GitHub stand-in.
pub(crate) async fn install_publishing(
    supervisor: &mut Supervisor,
    fleet_name: &str,
    extra: &[(&str, &str)],
    github: reqwest::Client,
) -> Scenario {
    install_subscriber();
    let exclusive = SCENARIOS.lock().await;
    let database_url = scenario_database(&lane(DATABASE_LANE_KNOB));
    let env = daemon_environment(&database_url, None, extra);
    let booted =
        boot_with_github_client(&env, EPHEMERAL, supervisor, Arc::new(MintedToken), github)
            .await
            .expect("the lane's Postgres and NATS are up");
    install_on(
        booted,
        exclusive,
        (fleet_name, &[], None),
        crate::e2e::REQUEST_JSON,
    )
    .await
}

/// Installs a corpus definition on a daemon with its own vendor boundaries.
pub(crate) async fn install_on(
    booted: Booted,
    exclusive: tokio::sync::MutexGuard<'static, ()>,
    (fleet_name, secrets, channel): (&str, &[Secret], Option<&str>),
    request_json: &str,
) -> Scenario {
    let now = af_core::clock::now();
    let (_unused, workspace, tenant) = unique_ids();
    seed_workspace(&booted, &workspace, &tenant, now).await;
    seed_wallet(&booted, &tenant, DEEP_POOL, now).await;
    seed_model_rate(&booted, now).await;
    let default = seed_platform_default(&booted, &workspace, now).await;
    seed_provider_key(&booted, &workspace, now).await;
    seal_credentials(&booted, &workspace, secrets, now).await;
    let fleet = install(&booted, &workspace, &tenant, fleet_name, now, channel).await;
    let enrolled = enrol(&booted, &fleet, now).await;
    let turn_id = enqueue_body(
        &booted,
        booted.bus.clone(),
        &fleet,
        &workspace,
        TurnKind::Chat,
        request_json,
    )
    .await;
    Scenario {
        base: format!("http://{}", booted.address),
        fleet,
        workspace,
        tenant,
        turn_id,
        runner_id: enrolled.0,
        token: enrolled.1,
        native: tokio::sync::OnceCell::new(),
        seeded_at: now,
        booted,
        _default: default,
        _exclusive: exclusive,
    }
}

/// Boots the daemon on the lane's database with [`MintedToken`] standing in
/// for GitHub's token endpoint.
async fn boot_minting(
    supervisor: &mut Supervisor,
    provider_base: Option<&str>,
    extra: &[(&str, &str)],
) -> Booted {
    let database_url = scenario_database(&lane(DATABASE_LANE_KNOB));
    let env = daemon_environment(&database_url, provider_base, extra);
    let endpoint = extra
        .iter()
        .find(|(key, _)| *key == agentsfleetd::preflight::SLACK_API_URL_KNOB);
    let boot = if let Some((_, endpoint)) = endpoint {
        boot_with_connector_boundary(
            &env,
            EPHEMERAL,
            supervisor,
            Arc::new(MintedToken),
            (*endpoint).to_owned(),
        )
        .await
    } else {
        boot_with_exchanger(&env, EPHEMERAL, supervisor, Arc::new(MintedToken)).await
    };
    boot.expect("the lane's Postgres and NATS are up")
}

/// Seals the GitHub handle for a fresh installation, lands that
/// installation's routing row, then seals every credential the fleet
/// declares.
async fn seal_credentials(booted: &Booted, workspace: &Uuid7, secrets: &[Secret], now: Timestamp) {
    let installation = fresh_installation();
    seal_kind(
        booted,
        workspace,
        "github",
        afd_vault::Kind::Connection,
        &github_handle(&installation),
        now,
    )
    .await;
    seed_install(booted, workspace, &installation, now).await;
    for secret in secrets {
        seal(
            booted,
            workspace,
            secret.name,
            &secret.body.to_string(),
            now,
        )
        .await;
    }
}
