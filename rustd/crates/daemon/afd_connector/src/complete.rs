//! Redeeming the code and landing the grant — the second half of a connect.
//!
//! # One exchange, five handles
//!
//! The redeem is provider-agnostic: an authorization code posted to whichever
//! endpoint issued it. What differs is what the answer MEANS, and that is the
//! per-provider parse — Slack's install envelope, the ordinary refresh triple,
//! and the two extras that ride it. Splitting there keeps a new refresh
//! connector a small delta rather than a copied file.
//!
//! # Jira pays for a second round trip, and it is not optional
//!
//! Atlassian's token names no site, and every later API path is built from a
//! cloud id. Landing the grant without one stores a credential with nowhere to
//! spend it — see [`crate::jira`]. The call happens BEFORE the vault write, so
//! a site listing that fails leaves nothing half-connected.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::id::Uuid7;
use jiff::Timestamp;
use serde_json::Value;
use tokio::sync::Notify;
use tracing::Instrument as _;

/// Tracks in-flight background webhook registrations so shutdown and tests can
/// await completion deterministically without polling sleeps.
#[derive(Debug, Clone, Default)]
pub(crate) struct PendingWebhooks {
    in_flight: Arc<AtomicUsize>,
    done: Arc<Notify>,
}

struct PendingWebhookGuard(PendingWebhooks);

impl Drop for PendingWebhookGuard {
    fn drop(&mut self) {
        if self.0.in_flight.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.done.notify_waiters();
        }
    }
}

impl PendingWebhooks {
    fn enter(&self) -> PendingWebhookGuard {
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        PendingWebhookGuard(self.clone())
    }

    pub(crate) async fn drain(&self) {
        loop {
            let notified = self.done.notified();
            if self.in_flight.load(Ordering::Acquire) == 0 {
                return;
            }
            notified.await;
        }
    }
}

use crate::connect::{Connectors, Spent};
use crate::error::{self, Result};
use crate::exchange::Exchanged;
use crate::github::{self, Found};
use crate::grant::{Grant, parse};
use crate::provider::Provider;
use crate::registry::Archetype;
use crate::zoho;

/// What one connect is being finished with.
///
/// A struct rather than six positional arguments, for the reason
/// [`crate::connect::Starting`] is one: `code` and `redirect_uri` are both
/// `&str`, and a transposition posts the callback URL as the authorization
/// code — which the provider refuses with a sentence nobody can act on.
#[derive(Debug, Clone, Copy)]
pub struct Finishing<'f> {
    /// The workspace holding this deployment's own platform credentials.
    pub admin: &'f Uuid7,
    /// What is being connected to.
    pub provider: Provider,
    /// The receipt proving the state was verified, checked and consumed.
    pub spent: &'f Spent,
    /// The authorization code the provider sent back.
    pub code: &'f str,
    /// Which data centre issued it, for the one provider that has several.
    pub location: Option<&'f str>,
    /// The App installation GitHub's return claimed, when it claimed one.
    ///
    /// Already shape-checked by the handler; the claim is PROBED here, never
    /// trusted — see [`crate::github`].
    pub installation_id: Option<&'f str>,
    /// The callback URI the code was minted against, echoed exactly.
    pub redirect_uri: &'f str,
    /// This deployment's public API origin (for example `https://api.agentsfleet.net`),
    /// used to build provider webhook event URLs instead of the dashboard `redirect_uri`.
    pub api_base_url: &'f str,
}

/// What a completed connect answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landed {
    /// The grant is sealed and whatever it routes is routed.
    Connected,
    /// This deployment has configured no app for the provider.
    NotConfigured,
}

impl Connectors {
    /// Redeems `code` and lands the grant in the workspace the state named.
    ///
    /// Takes a [`Spent`] rather than a workspace: the receipt is what proves
    /// the state was verified, checked against its starter, and consumed — see
    /// [`crate::connect`] on why that ordering is a type.
    ///
    /// # Errors
    /// Reports a provider that could not be reached, one that answered and
    /// refused, an answer carrying no readable grant, and a vault or datastore
    /// that would not take the write.
    pub async fn finish(&self, finishing: Finishing<'_>, now: Timestamp) -> Result<Landed> {
        let Some(credentials) = self
            .app
            .credentials(finishing.admin, finishing.provider)
            .await?
        else {
            return Ok(Landed::NotConfigured);
        };
        let provider_id = finishing.provider.id();
        let endpoint = token_endpoint(finishing.provider, finishing.location);
        let exchanged = self
            .exchange
            .redeem(
                finishing.provider,
                &endpoint,
                &credentials,
                finishing.code,
                finishing.redirect_uri,
                &finishing.spent.nonce,
            )
            .instrument(tracing::info_span!(
                "oauth.exchange",
                provider = provider_id
            ))
            .await?;
        let (grant, pending_webhook) = self
            .read(
                finishing.provider,
                &exchanged,
                finishing.location,
                finishing.installation_id,
                finishing.api_base_url,
                now,
            )
            .instrument(tracing::info_span!(
                "oauth.discover",
                provider = provider_id
            ))
            .await?;
        let workspace = finishing.spent.workspace();
        let subject = Some(finishing.spent.authenticated_subject.as_str());
        self.grants
            .land_for(workspace, finishing.provider, &grant, now, subject)
            .instrument(tracing::info_span!("vault.land", provider = provider_id))
            .await?;
        if let Some(pending) = pending_webhook {
            let connectors = self.clone();
            let workspace = workspace.clone();
            let provider = finishing.provider;
            let guard = self.pending_webhooks.enter();
            let span = tracing::info_span!("webhook.register", provider = provider_id);
            drop(tokio::spawn(
                async move {
                    let _guard = guard;
                    connectors
                        .finish_pending_webhook(&workspace, provider, pending)
                        .await;
                }
                .instrument(span),
            ));
        }
        Ok(Landed::Connected)
    }

    pub(crate) async fn finish_pending_webhook(
        &self,
        workspace: &Uuid7,
        provider: Provider,
        pending: crate::complete_oauth::PendingWebhook,
    ) {
        let Some(webhook_id) = self.register_pending_webhook(&pending).await else {
            return;
        };
        let account_id = pending.external_account_id();
        let provider_id = provider.id();
        match self
            .grants
            .set_install_webhook_id(workspace, provider, account_id, &webhook_id)
            .await
        {
            Ok(0) => {
                let event = "connector_webhook_id_orphaned";
                tracing::warn!(provider = provider_id, event);
                self.cleanup_orphaned_webhook(&pending, &webhook_id).await;
            }
            Ok(_) => {
                let event = "connector_webhook_registered";
                tracing::info!(provider = provider_id, event);
            }
            Err(fault) => {
                let code = fault.code();
                let event = "connector_webhook_id_persist_failed";
                tracing::warn!(provider = provider_id, error_code = %code, event);
            }
        }
    }

    /// The provider's answer, as the handle this daemon will seal, plus any
    /// per-workspace webhook registration to run after the secret has landed.
    async fn read(
        &self,
        provider: Provider,
        exchanged: &Exchanged,
        location: Option<&str>,
        installation_id: Option<&str>,
        api_base_url: &str,
        now: Timestamp,
    ) -> Result<(Grant, Option<crate::complete_oauth::PendingWebhook>)> {
        let body: Value = serde_json::from_str(exchanged.body())
            .map_err(|_unreadable| error::exchange_unreadable())?;
        let connected_at = self.grants.stamp(now);

        // Total over the providers, so a sixth cannot land with an exchange
        // that works and a handle nobody wrote.
        let grant = match provider {
            Provider::Slack => parse::slack(&body),
            Provider::Zoho => {
                return self
                    .read_zoho(&body, location, api_base_url, connected_at)
                    .await;
            }
            Provider::Jira => return self.read_jira(&body, api_base_url, connected_at).await,
            Provider::Linear => return Ok((self.read_linear(&body, connected_at).await?, None)),
            Provider::NotionMcp | Provider::SentryMcp => {
                crate::mcp::hosted::grant(provider, &body, connected_at)
            }
            // A GitHub App's user-authorization answer is a bearer for the
            // PERSON, with no installation behind it. The installation is the
            // second round trip — see [`crate::github`] — and it is the one
            // arm here that can refuse on its own terms rather than as an
            // unreadable exchange.
            Provider::GitHub => {
                return Ok((
                    self.read_github(&body, installation_id, connected_at)
                        .await?,
                    None,
                ));
            }
        };

        grant
            .map(|grant| (grant, None))
            .ok_or_else(error::exchange_unreadable)
    }

    /// GitHub's grant: the one installation the authorized person reaches.
    ///
    /// # Errors
    /// The ownership code for none, several, or a claim the token does not
    /// open — nothing is sealed on any of them — beside the vendor failures
    /// the second call can raise.
    async fn read_github(
        &self,
        body: &Value,
        installation_id: Option<&str>,
        connected_at: Timestamp,
    ) -> Result<Grant> {
        let token = github::access_token(body).ok_or_else(error::exchange_unreadable)?;
        let found = github::resolve(
            &self.client,
            self.exchange.pinned_endpoint(),
            token,
            installation_id,
        )
        .await?;
        let reason = found.reason();
        match found {
            Found::One(installation) => Ok(github::grant(&installation, connected_at)),
            Found::None | Found::Several => {
                // Hoisted: the `log` bridge duplicates field expressions and
                // llvm-cov scores the dead copy.
                let provider = Provider::GitHub.id();
                let claimed = installation_id.is_some();
                {
                    let event = &"connector_installation_unresolved";
                    tracing::warn!(provider, reason, claimed, event);
                };
                Err(error::installation_unresolved(reason))
            }
        }
    }

    /// Waits for all in-flight background webhook registrations to finish.
    pub async fn drain_pending_webhooks(&self) {
        self.pending_webhooks.drain().await;
    }
}

/// Where this provider's code is redeemable.
///
/// Per-callback rather than per-provider for exactly one connector: a Zoho code
/// is only redeemable at the data centre that issued it, named by the
/// callback's own `location`. Everything else answers its registry endpoint.
pub(crate) fn token_endpoint(provider: Provider, location: Option<&str>) -> String {
    match (provider, provider.archetype()) {
        (Provider::Zoho, _) => zoho::token_endpoint(location),
        (_, Archetype::Oauth2(flow)) => flow.token_endpoint.to_owned(),
        (_, Archetype::AppInstall(install)) => install.token_endpoint.to_owned(),
    }
}
