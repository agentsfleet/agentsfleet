//! The connector answer-delivery worker, spawned here and nowhere else.
//!
//! `afd_outbound` knows what a delivery IS and how a failed one ends; this file
//! knows that this daemon runs one, and what it is built over. All five
//! connectors (`Slack`, `GitHub`, `Linear`, `Jira`, `Zoho`) are wired with
//! concrete posters and honor per-fleet `fleet.access_restrictions`.

use std::sync::Arc;

use af_core::error_code::{Coded as _, Logged};
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use afd_app::{Grants, Provider, webhook_reg};
use afd_approval::AccessRestrictions;
use afd_credential::credential::{Ask, Broker, GithubAccess, Outcome, Retry};
use afd_db::Db;
use afd_outbound::{
    GITHUB_API_BASE, GitHubPoster, JIRA_API_BASE, JiraPoster, LINEAR_API_BASE, LinearPoster,
    OutboundAuth, Posters, SlackPoster, TokenLookup, TokenSource, Worker, ZohoPoster,
};
use afd_vault::Vault;

use crate::supervisor::Supervisor;

mod webhook_refresh;

/// The supervised name of the answer-delivery worker.
pub const OUTBOUND_WORKER: &str = "app:outbound";

/// The supervised name of the periodic dynamic-webhook renewal worker.
pub const WEBHOOK_REFRESH_WORKER: &str = webhook_refresh::WEBHOOK_REFRESH_WORKER;

/// Token resolver backed by `Grants` + the shared credential `Broker`,
/// checking `fleet.access_restrictions` whenever an outbound delivery belongs
/// to a fleet.
#[derive(Debug, Clone)]
struct BrokerTokens {
    restrictions: AccessRestrictions,
    grants: Grants,
    vault: Vault,
    broker: Option<Arc<Broker>>,
}

impl BrokerTokens {
    async fn check_restriction(
        &self,
        fleet: Option<&Uuid7>,
        provider: Provider,
    ) -> Option<TokenLookup> {
        let fleet_id = fleet?;
        match self
            .restrictions
            .is_vault_restricted(fleet_id, provider.id())
            .await
        {
            Ok(true) => Some(TokenLookup::Permanent("fleet_access_restricted")),
            Ok(false) => None,
            Err(_) => Some(TokenLookup::Retryable("fleet_restriction_check_failed")),
        }
    }

    async fn rotate_refresh_if_returned(
        &self,
        tenant: &Uuid7,
        provider: Provider,
        posted: Option<&str>,
        replacement: Option<&str>,
    ) {
        let (Some(posted), Some(replacement)) = (posted, replacement) else {
            return;
        };
        if let Err(error) = afd_credential::secrets::rotate_refresh_token(
            &self.vault,
            tenant,
            provider.grant_key(),
            posted,
            replacement,
        )
        .await
        {
            let Logged { error_code, reason } = error.logged();
            let (tenant_id, provider, event) = (
                tenant.as_str(),
                provider.id(),
                "outbound_refresh_rotation_failed",
            );
            tracing::warn!(event, tenant_id, error_code, reason, provider); // log-id-allowed: tenant id correlates failed outbound refresh rotation across tenant installs
        }
    }
}

impl TokenSource for BrokerTokens {
    async fn resolve(
        &self,
        workspace: &Uuid7,
        fleet: Option<&Uuid7>,
        provider: Provider,
    ) -> TokenLookup {
        let tenant = workspace;
        if let Some(refused) = self.check_restriction(fleet, provider).await {
            return refused;
        }

        let handle = match self.grants.grant_handle(tenant, provider).await {
            Ok(Some(handle)) => handle,
            Ok(None) => return TokenLookup::Permanent("app_connection_missing"),
            Err(_store) => return TokenLookup::Retryable("app_connection_load_failed"),
        };
        let cloud_id = handle.field("cloud_id").map(str::to_owned);
        let org_id = handle.field(webhook_reg::HANDLE_ORG_ID).map(str::to_owned);
        let api_base = handle
            .field(webhook_reg::HANDLE_API_DOMAIN)
            .map(str::to_owned);

        if let Some(token) = handle.direct_token() {
            return TokenLookup::Ready(OutboundAuth {
                token,
                cloud_id,
                org_id,
                api_base,
            });
        }

        let Some(broker) = self.broker.as_ref() else {
            return TokenLookup::Permanent("app_broker_unavailable");
        };
        match broker
            .mint(Ask {
                tenant_id: tenant,
                handle: handle.raw(),
                github_access: GithubAccess::Full,
                now: af_core::clock::now(),
            })
            .await
        {
            Outcome::Ok(minted) => {
                self.rotate_refresh_if_returned(
                    tenant,
                    provider,
                    handle.field(af_core::credential::FIELD_REFRESH_TOKEN),
                    minted.rotated_refresh_token.as_deref().map(String::as_str),
                )
                .await;
                TokenLookup::Ready(OutboundAuth {
                    token: SecretString::new((*minted.token).clone()),
                    cloud_id,
                    org_id,
                    api_base,
                })
            }
            Outcome::MintFailed(Retry::Transient) => TokenLookup::Retryable("app_mint_retry"),
            Outcome::MintFailed(Retry::Permanent) => TokenLookup::Permanent("app_mint_permanent"),
            Outcome::ReconnectRequired => TokenLookup::Permanent("app_reconnect_required"),
            Outcome::Unconfigured => TokenLookup::Permanent("app_unconfigured"),
            Outcome::UnknownApp => TokenLookup::Permanent("app_unknown"),
        }
    }
}

/// Starts the answer-delivery worker under `supervisor`.
///
/// # Errors
/// The ping subscription would not open.
#[expect(
    clippy::too_many_arguments,
    reason = "composition root wiring the five outbound posters from already-opened boot resources"
)]
pub(crate) async fn spawn(
    supervisor: &mut Supervisor,
    database: &Db,
    bus: afd_bus::Handle,
    vault: Vault,
    broker: Option<Arc<Broker>>,
    vendor_client: reqwest::Client,
    slack_api_base: String,
    settings: &crate::preflight::runtime::OperationalSettings,
) -> afd_bus::Result<()> {
    let wake = bus.subscribe(&afd_bus::Subject::DeliveryWake).await?;
    let grants = Grants::new(vault.clone(), database.clone(), Entropy::new());
    let tokens = BrokerTokens {
        restrictions: AccessRestrictions::new(database.clone(), Entropy::new()),
        grants: grants.clone(),
        vault,
        broker,
    };
    let refresh_grants = grants.clone();
    let refresh_tokens = tokens.clone();
    let refresh_client = vendor_client.clone();
    let worker = Worker::new(
        database.clone(),
        wake,
        Posters {
            slack: SlackPoster::new(grants, vendor_client.clone(), slack_api_base)
                .with_restrictions(database.clone())
                .with_deadlines(settings.tuning.slack_deadlines()),
            github: GitHubPoster::new(tokens.clone(), vendor_client.clone(), GITHUB_API_BASE),
            linear: LinearPoster::new(tokens.clone(), vendor_client.clone(), LINEAR_API_BASE),
            jira: JiraPoster::new(tokens.clone(), vendor_client.clone(), JIRA_API_BASE),
            zoho: ZohoPoster::new(tokens, vendor_client, None),
        },
        Entropy::new(),
    )
    .with_retries(settings.outbound_retries);
    supervisor.spawn(OUTBOUND_WORKER, move |token| worker.run(token));
    supervisor.spawn(webhook_refresh::WEBHOOK_REFRESH_WORKER, move |token| {
        webhook_refresh::run_refresh_loop(
            refresh_grants,
            refresh_tokens,
            refresh_client,
            None,
            af_core::clock::SystemClock,
            token,
        )
    });
    Ok(())
}

#[cfg(all(test, feature = "test-util"))]
mod test_integration_rotation;
#[cfg(all(test, feature = "test-util"))]
mod test_integration_webhook_due;
#[cfg(all(test, feature = "test-util"))]
mod test_integration_webhook_refresh;
