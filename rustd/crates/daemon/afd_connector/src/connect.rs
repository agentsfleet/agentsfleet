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
use crate::registry::Archetype;
use crate::state::{self, Rejected, Verified, nonce};

/// Where a person is sent to consent, or why they cannot be.
#[derive(Debug, Clone)]
pub enum Started {
    /// The provider's consent screen, with this round-trip's state on it.
    Consent(String),
    /// This deployment has configured no app for the provider.
    ///
    /// A value rather than an error, because nothing failed: an operator has
    /// not set the connector up, and the caller renders `UZ-CONN-001` for it.
    NotConfigured,
}

/// What one connect is being started for.
///
/// A struct rather than six positional arguments, and the reason is the pair a
/// caller could silently swap: `subject` and `redirect_uri` are both `&str`,
/// and transposing them mints a state bound to a URL and sends the person to a
/// callback named after their identity. Named fields make that a compile error
/// (`dispatch/write_rust.md`, RULE FN-RS).
#[derive(Debug, Clone, Copy)]
pub struct Starting<'s> {
    /// The workspace holding this deployment's own platform credentials.
    pub admin: &'s Uuid7,
    /// The workspace being connected.
    pub workspace: &'s Uuid7,
    /// What is being connected to.
    pub provider: Provider,
    /// Who pressed Connect, as the identity provider names them.
    pub subject: &'s str,
    /// Where the provider sends the browser back.
    pub redirect_uri: &'s str,
    /// What this deployment signs install states with.
    pub secret: &'s SecretBytes,
}

/// A state that has been verified, checked against its starter, and SPENT.
///
/// The receipt [`Connectors::finish`] requires — see the module note on why the
/// ordering is a type rather than a convention. Carries the workspace it was
/// minted for, parsed, so the completion cannot be pointed at another one.
#[derive(Clone)]
pub struct Spent {
    pub(crate) authenticated_subject: String,
    pub(crate) nonce: String,
    /// The workspace this connect lands in.
    workspace: Uuid7,
}

impl std::fmt::Debug for Spent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spent")
            .field("workspace", &self.workspace)
            .finish_non_exhaustive()
    }
}

impl Spent {
    /// The workspace this connect lands in.
    #[must_use]
    pub const fn workspace(&self) -> &Uuid7 {
        &self.workspace
    }
}

/// Everything a connect round-trip acts through.
///
/// Cheap to clone: every field is a handle over a shared pool, a shared key, or
/// a shared client.
#[derive(Debug, Clone)]
pub struct Connectors {
    platform_admin: Option<Uuid7>,
    mcp_probe: Arc<dyn McpProbe>,
    webhook_jwks: Arc<dyn crate::webhook_jwks::WebhookJwks>,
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

    /// Substitutes the regional webhook JWKS fetcher for unit and integration tests.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn with_webhook_jwks(mut self, jwks: Arc<dyn crate::webhook_jwks::WebhookJwks>) -> Self {
        self.webhook_jwks = jwks;
        self
    }

    /// Fetches a provider's cached regional RS256 JWKS key set.
    pub async fn webhook_jwks(
        &self,
        url: &str,
        force_refresh: bool,
    ) -> Option<Arc<afd_identity::JwkKeySet>> {
        self.webhook_jwks.fetch(url, force_refresh).await
    }

    /// Pins every vendor call to a lane's existing exchange boundary.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn pointed_at(mut self, endpoint: String) -> Self {
        self.webhook_jwks = Arc::new(crate::webhook_jwks::HttpWebhookJwks::new(
            self.client.clone(),
            Some(endpoint.clone()),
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
        let webhook_jwks = Arc::new(crate::webhook_jwks::HttpWebhookJwks::new(
            client.clone(),
            pinned,
        ));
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
    /// The nonce is remembered BEFORE the URL is answered. A state whose slot
    /// was never written verifies at the callback and then fails to spend,
    /// which reads to the person as a forged callback for a connect they
    /// watched themselves start.
    ///
    /// # Errors
    /// Reports a host short of entropy, a store that would not remember the
    /// nonce, and a vault that would not answer for this deployment's app.
    pub async fn start(&self, starting: Starting<'_>, now: Timestamp) -> Result<Started> {
        let Starting {
            admin,
            workspace,
            provider,
            subject,
            redirect_uri,
            secret,
        } = starting;
        let Some(credentials) = self.app.credentials(admin, provider).await? else {
            return Ok(Started::NotConfigured);
        };

        let binding = provider.state_binding();
        let nonce = nonce::mint(&self.entropy)?;
        let ttl = self.timing.state_ttl;
        let state = state::sign(
            binding,
            secret,
            workspace.as_str(),
            subject,
            &nonce,
            now,
            ttl,
        );
        nonce::remember(&self.database, provider, &nonce, ttl).await?;

        // Both archetypes start the same way — a consent screen carrying a
        // signed state — and differ only in what the code is redeemed FOR. The
        // match is here rather than a field on the flow because a third
        // archetype must fail to compile until somebody says where it sends a
        // person.
        let flow = match provider.archetype() {
            Archetype::Oauth2(flow) => flow,
            Archetype::AppInstall(install) => crate::registry::Oauth2Flow {
                authorize_endpoint: install.authorize_endpoint,
                token_endpoint: install.token_endpoint,
                // A GitHub App carries its own permissions rather than OAuth
                // scopes, so there is no list.
                scopes: "",
                extra_query: &[],
                refresh: false,
            },
        };

        // Hoisted: the `log` bridge duplicates field expressions and llvm-cov
        // scores the dead copy.
        let workspace_id = workspace.as_str();
        let provider_id = provider.id();
        {
            let event = &"connector_connect_initiated";
            tracing::debug!(workspace_id, provider = provider_id, event);
        };
        // Every shipped endpoint parses — `crate::registry`'s suite pins each
        // one — so only a registry edit that broke one reaches the refusal,
        // and refusing the connect beats sending a person to nowhere.
        Ok(
            oauth::authorize_url(flow, &credentials.client_id, redirect_uri, &state)
                .and_then(|url| crate::mcp::hosted::authorize(provider, url, &credentials, &nonce))
                .map_or(Started::NotConfigured, Started::Consent),
        )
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
        let workspace = Uuid7::parse(verified.workspace())?;
        Ok(nonce::consume(&self.database, provider, verified.nonce())
            .await?
            .then_some(Spent {
                workspace,
                authenticated_subject: subject.clone(),
                nonce: verified.nonce().to_owned(),
            }))
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test asserts invariants")]
    use super::Spent;
    use af_core::id::Uuid7;

    /// A spent round-trip reaches logs by its workspace, never by the person who completed it.
    #[test]
    fn a_spent_round_trip_debugs_without_its_subject() {
        let workspace = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("UUIDv7");
        let spent = Spent {
            nonce: String::new(),
            authenticated_subject: "user_who_finished_it".to_owned(),
            workspace,
        };
        assert_eq!(
            format!("{spent:?}"),
            r#"Spent { workspace: Uuid7("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f"), .. }"#
        );
    }
}
