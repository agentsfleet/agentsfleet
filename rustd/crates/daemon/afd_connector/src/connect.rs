//! The connect flow, in the order that makes it safe.
//!
//! ```text
//!   start    mint a nonce, remember it, sign a state, build the authorize URL
//!   verify   signature, window, and WHO is presenting it — no store touched
//!   spend    the nonce, once, after the caller has re-authorised the workspace
//!   finish   redeem the code and land the grant   (see `crate::complete`)
//! ```
//!
//! # The ordering is enforced by the types, not by a comment
//!
//! [`Spent`] is constructible only by [`Connectors::spend`], and
//! [`Connectors::finish`] takes one. So a caller cannot redeem a code for a
//! state it has not spent, and it cannot spend one it has not verified —
//! [`Connectors::spend`] takes a [`Verified`], which only [`Connectors::verify`]
//! produces. Writing the four steps in one function would reach the same
//! ordering by trusting nobody reorders them; the types make the trust unneeded.
//!
//! # Why the workspace check sits BETWEEN verify and spend
//!
//! Consuming a nonce is destructive: whoever consumes it ends that connect
//! round-trip for everybody. If the spend came first, any authenticated person
//! who obtained a state — from a browser log, a referrer header, a shared
//! screen — could burn the starter's in-flight connect without being able to
//! complete it themselves. So the identity and workspace checks come first and
//! the spend is the last thing before the vendor call. The header of
//! `crate::state` states the same ordering rule from the state's side.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretBytes;
use afd_db::Db;
use jiff::Timestamp;

use crate::app::PlatformApp;
use crate::error::Result;
use crate::exchange::Exchange;
use crate::grant::Grants;
use crate::mcp::{DEFAULT_PROBE_TIMEOUT, HttpMcpProbe, McpProbe, McpServers};
use crate::oauth;
use crate::provider::Provider;
use crate::registry::catalogue::{Flow, Hosted, Oauth2Flow};
use crate::state::{self, Rejected, Verified, nonce};
use crate::webhook_jwks::{HttpWebhookJwks, JwksFetchError, WebhookJwks};

#[path = "connect_types.rs"]
mod types;

pub use self::types::{Spent, Started, Starting};

/// Everything a connect round-trip acts through.
///
/// Cheap to clone: every field is a handle over a shared pool, a shared key, or
/// a shared client.
#[derive(Debug, Clone)]
pub struct Connectors {
    platform_admin: Option<Uuid7>,
    mcp_probe: Arc<dyn McpProbe>,
    webhook_jwks: Arc<dyn WebhookJwks>,
    /// This deployment's own app credentials, and Slack's signing secret.
    pub(crate) app: PlatformApp,
    /// Where a completed connect lands.
    pub(crate) grants: Grants,
    /// The vendor conversation.
    pub(crate) exchange: Exchange,
    /// The client Jira's second call goes out on.
    ///
    /// The same client [`Self::exchange`] holds, kept here too because that one
    /// is a private field of a type whose whole surface is the token exchange —
    /// and a `client()` accessor on it would be an invitation to make some
    /// other call through the exchange.
    pub(crate) client: reqwest::Client,
    /// Where a round-trip's single-use slot lives.
    pub(crate) database: Db,
    /// Where a nonce is drawn from.
    pub(crate) entropy: Entropy,
    /// How long a connect's state verifies and a thread read may take.
    pub(crate) timing: Timing,
    pub(crate) webhook_tasks: tokio_util::task::TaskTracker,
}

/// A deployment's connect-flow and thread-read bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How long a connect round-trip may take before its state stops
    /// verifying; see [`crate::STATE_TTL_SECONDS`].
    pub state_ttl: std::time::Duration,
    /// How long reading a Slack thread may take; see
    /// [`crate::slack::READ_DEADLINE`].
    pub slack_read: std::time::Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            state_ttl: std::time::Duration::from_secs(u64::from(crate::STATE_TTL_SECONDS)),
            slack_read: crate::slack::READ_DEADLINE,
        }
    }
}

impl Connectors {
    /// Workspace remote HTTPS MCP server store backed by this connector plane's
    /// database pool, vault, entropy source, and HTTP client.
    #[must_use]
    pub fn mcp(&self) -> McpServers {
        McpServers::with_probe(
            self.database.clone(),
            self.grants.vault().clone(),
            self.entropy.clone(),
            Arc::clone(&self.mcp_probe),
        )
        .with_hosted_oauth(
            self.platform_admin.clone(),
            self.client.clone(),
            self.exchange.pinned_endpoint(),
        )
    }

    /// Substitutes the remote probe for integration tests while retaining the workspace stores.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_mcp_probe(mut self, probe: Arc<dyn McpProbe>) -> Self {
        self.mcp_probe = probe;
        self
    }

    /// Fetches a provider's cached regional RS256 JWKS key set.
    ///
    /// # Errors
    /// Returns [`JwksFetchError`] if no cached key set is available and live
    /// fetching fails.
    pub async fn webhook_jwks(
        &self,
        url: &str,
        force_refresh: bool,
    ) -> core::result::Result<Arc<afd_identity::JwkKeySet>, JwksFetchError> {
        self.webhook_jwks.fetch(url, force_refresh).await
    }

    /// Pins every vendor call to a lane's existing exchange boundary.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn pointed_at(mut self, endpoint: String) -> Self {
        self.webhook_jwks = Arc::new(HttpWebhookJwks::with_refresh_interval(
            self.client.clone(),
            Some(endpoint.clone()),
            std::time::Duration::ZERO,
        ));
        self.exchange = self.exchange.pointed_at(endpoint);
        self
    }

    /// Binds the flow to its stores, its vendor client and its entropy.
    #[must_use]
    pub fn new(
        app: PlatformApp,
        grants: Grants,
        exchange: Exchange,
        client: reqwest::Client,
        database: Db,
        entropy: Entropy,
    ) -> Self {
        let pinned = exchange.pinned_endpoint().map(str::to_owned);
        let webhook_jwks = Arc::new(HttpWebhookJwks::new(client.clone(), pinned));
        Self {
            mcp_probe: Arc::new(HttpMcpProbe::new(client.clone(), DEFAULT_PROBE_TIMEOUT)),
            webhook_jwks,
            app,
            grants,
            exchange,
            client,
            database,
            entropy,
            platform_admin: None,
            timing: Timing::default(),
            webhook_tasks: tokio_util::task::TaskTracker::new(),
        }
    }

    /// Bind hosted token refresh to this deployment's platform app credentials.
    #[must_use]
    pub fn with_platform_admin(mut self, admin: Option<Uuid7>) -> Self {
        self.platform_admin = admin;
        self
    }

    /// This flow under a deployment's own state lifetime and read bound.
    #[must_use]
    pub const fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    /// Starts a connect: a remembered nonce, a signed state, a consent URL.
    ///
    /// The app's row is read here, on every connect, so an edited address or
    /// permission is what the next person is sent to.
    ///
    /// The nonce is remembered BEFORE the URL is answered. A state whose slot
    /// was never written verifies at the callback and then fails to spend,
    /// which reads to the person as a forged callback for a connect they
    /// watched themselves start.
    ///
    /// # Errors
    /// Reports a host short of entropy, a store that would not remember the
    /// nonce, and a vault that would not answer for this deployment's app.
    pub async fn start(&self, starting: Starting<'_>, now: Timestamp) -> Result<Started> {
        let Some(app) = self.listed(starting.provider).await? else {
            return Ok(Started::Unlisted);
        };
        if app.retired {
            return Ok(Started::NotConfigured);
        }
        match &app.flow {
            Flow::Subscription(flow) => {
                let Some(creds) = self
                    .app
                    .subscription_credentials(starting.admin, starting.provider)
                    .await?
                else {
                    return Ok(Started::NotConfigured);
                };
                let (state, _nonce) = self.issue_state(&starting, now).await?;
                Self::log_connect_initiated(starting.tenant, starting.provider);
                Ok(crate::subscription::subscribe_url(
                    flow,
                    &creds.subscription_code,
                    starting.redirect_uri,
                    &state,
                )
                .map_or(Started::NotConfigured, Started::Consent))
            }
            Flow::Oauth2(flow) | Flow::Hosted(Hosted { sign_in: flow, .. }) => {
                self.start_oauth(starting, flow, now).await
            }
        }
    }

    async fn start_oauth(
        &self,
        starting: Starting<'_>,
        flow: &Oauth2Flow,
        now: Timestamp,
    ) -> Result<Started> {
        let Some(credentials) = self
            .app
            .credentials(starting.admin, starting.provider)
            .await?
        else {
            return Ok(Started::NotConfigured);
        };
        let (state, nonce) = self.issue_state(&starting, now).await?;
        Self::log_connect_initiated(starting.tenant, starting.provider);
        Ok(
            oauth::authorize_url(flow, &credentials.client_id, starting.redirect_uri, &state)
                .and_then(|url| {
                    crate::mcp::hosted::authorize(starting.provider, url, starting.secret, &nonce)
                })
                .map_or(Started::NotConfigured, Started::Consent),
        )
    }

    async fn issue_state(
        &self,
        starting: &Starting<'_>,
        now: Timestamp,
    ) -> Result<(String, String)> {
        let binding = starting.provider.state_binding();
        let nonce = nonce::mint(&self.entropy)?;
        let ttl = self.timing.state_ttl;
        let state = state::sign(
            binding,
            starting.secret,
            starting.tenant.as_str(),
            starting.subject,
            &nonce,
            now,
            ttl,
        );
        nonce::remember(&self.database, starting.provider, &nonce, ttl).await?;
        Ok((state, nonce))
    }

    fn log_connect_initiated(tenant: &Uuid7, provider: Provider) {
        // Hoisted: the `log` bridge duplicates field expressions and llvm-cov
        // scores the dead copy.
        let tenant_id = tenant.as_str();
        let provider_id = provider.id();
        {
            let event = &"connector_connect_initiated";
            tracing::debug!(tenant_id, provider = provider_id, event);
        };
    }

    /// Verifies a presented state and that this is the person who started it.
    ///
    /// Touches no store, so a state that is not going to be acted on costs
    /// nothing but a hash — which is what keeps a replay attempt from being a
    /// way to make this daemon do work.
    ///
    /// # Errors
    /// [`Rejected`], which the caller logs by [`Rejected::reason`] and answers
    /// as one code — see [`af_core::error_code::CONNECTOR_STATE_INVALID`].
    pub fn verify(
        &self,
        provider: Provider,
        secret: &SecretBytes,
        presented: &str,
        subject: &str,
        now: Timestamp,
    ) -> core::result::Result<Verified, Rejected> {
        let binding = provider.state_binding();
        let mut verified = state::verify(binding, secret, presented, now)?;
        if verified.subject_matches(binding, secret, subject) {
            verified.authenticated_subject = Some(subject.to_owned());
            Ok(verified)
        } else {
            Err(Rejected::ForeignSubject)
        }
    }

    /// Spends this round-trip's single-use slot, once.
    ///
    /// `Ok(None)` for a slot already spent or expired, which the caller answers
    /// exactly as it answers a forged state: both mean start the connect again.
    ///
    /// # Errors
    /// Reports a store that would not answer, and a workspace the state names
    /// that is not a canonical identifier — the latter is a state this
    /// deployment SIGNED carrying an unparseable id, so it is this daemon's
    /// fault rather than the caller's.
    pub async fn spend(&self, provider: Provider, verified: &Verified) -> Result<Option<Spent>> {
        let Some(subject) = verified.authenticated_subject.as_ref() else {
            return Ok(None);
        };
        let tenant = Uuid7::parse(verified.tenant())?;
        Ok(nonce::consume(&self.database, provider, verified.nonce())
            .await?
            .then_some(Spent {
                tenant,
                authenticated_subject: subject.clone(),
                nonce: verified.nonce().to_owned(),
            }))
    }

    /// Reports whether `tenant` currently holds the `connector.installs` row
    /// for `(provider, external_account_id)`.
    ///
    /// # Errors
    /// Reports a database failure.
    pub async fn install_held(
        &self,
        tenant: &Uuid7,
        provider: Provider,
        external_account_id: &str,
    ) -> Result<bool> {
        self.grants
            .install_held(tenant, provider, external_account_id)
            .await
    }
}
