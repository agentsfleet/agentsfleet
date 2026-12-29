//! The seam the connector routes act through.
//!
//! One trait over the whole connector surface, because a handler that held
//! only half of it could not finish a connect: the four round-trip steps and
//! the reads act through the same vaults, and splitting them would mean
//! two stubs in every suite that arranges either. The same argument
//! [`super::schedule::FleetSchedules`] makes for holding its CRUD and its fire
//! path together.
//!
//! # The ordering crosses the seam as types, not as a comment
//!
//! [`Verified`] is produced only by [`WorkspaceApps::verify`], [`Spent`]
//! only by [`WorkspaceApps::spend`], and
//! [`WorkspaceApps::finish`] takes a [`Spent`]. So a handler cannot
//! redeem a code for a state it has not spent, and cannot spend one it has not
//! verified — and neither can a stub, which is what keeps a suite from proving
//! an order production does not run.
//!
//! # Why `verify` is the one step that is not a future
//!
//! It touches no store: a signature check and a window check over bytes the
//! caller already holds. Keeping it synchronous is what makes a replayed
//! callback cost a hash rather than a round trip, and the signature is where
//! that is stated.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::secret::{SecretBytes, SecretString};
use afd_app::grant::BotIdentity;
use afd_app::mcp::{McpServerRecord, McpServers};
use afd_app::slack::{Replies, Thread, Unavailable};
use afd_app::{
    Catalogued, Connection, Finishing, Forgotten, InstallWebhookContext, JwksFetchError, Landed,
    Provider, Rejected, Result as AppResult, Spent, Started, Starting, Verified,
};
use afd_identity::JwkKeySet;
use jiff::Timestamp;

#[path = "app_impl.rs"]
mod production;

/// Everything the connector routes act through.
pub trait WorkspaceApps: Send + Sync + std::fmt::Debug + 'static {
    /// Starts a connect: a remembered nonce, a signed state, a consent URL.
    ///
    /// # Errors
    /// Reports a host short of entropy, a store that would not remember the
    /// nonce, and a vault that would not answer for this deployment's app. A
    /// provider this deployment has configured no app for is
    /// [`Started::NotConfigured`] and one no published app is
    /// [`Started::Unlisted`], neither an error.
    fn start(
        &self,
        starting: Starting<'_>,
        now: Timestamp,
    ) -> impl Future<Output = AppResult<Started>> + Send;

    /// Verifies a presented state and that this is the person who started it.
    ///
    /// # Errors
    /// [`Rejected`], which the caller logs by [`Rejected::reason`] and answers
    /// as one code — see [`af_core::error_code::APP_STATE_INVALID`].
    fn verify(
        &self,
        provider: Provider,
        secret: &SecretBytes,
        presented: &str,
        subject: &str,
        now: Timestamp,
    ) -> Result<Verified, Rejected>;

    /// Spends this round-trip's single-use slot, once.
    ///
    /// `Ok(None)` for a slot already spent or expired, which the caller answers
    /// exactly as it answers a forged state.
    ///
    /// # Errors
    /// Reports a store that would not answer, and a workspace the state names
    /// that is not a canonical identifier.
    fn spend(
        &self,
        provider: Provider,
        verified: &Verified,
    ) -> impl Future<Output = AppResult<Option<Spent>>> + Send;

    /// Redeems the code and lands the grant in the workspace the state named.
    ///
    /// # Errors
    /// Reports a provider that could not be reached, one that answered and
    /// refused, an answer carrying no readable grant, and a vault or datastore
    /// that would not take the write.
    fn finish(
        &self,
        finishing: Finishing<'_>,
        now: Timestamp,
    ) -> impl Future<Output = AppResult<Landed>> + Send;

    /// What `provider` signs its deliveries to this deployment with.
    ///
    /// Here rather than on [`super::WebhookIngress`] because the secret is a
    /// FIELD of the `app-<provider>` bag this seam already owns — the same
    /// document `start` reads its client credentials out of. Reaching it
    /// through the ingress seam would mean a second reader for one row and a
    /// second place for the key name to drift, which is the duplication
    /// `afd_app::app` exists as one module to avoid.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open. A deployment that configured no app, and an app carrying no
    /// signing secret, are both `Ok(None)`.
    fn signing_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<SecretBytes>>> + Send;

    /// Reads the platform OAuth `client_secret` for `provider` (used by OAuth 2.0
    /// `Authorization: Bearer <HS256 JWT>` dynamic webhook verification).
    ///
    /// # Errors
    /// Reports a datastore or vault error.
    fn app_client_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<SecretBytes>>> + Send;

    /// Reads a per-organization manual Admin UI webhook signing secret.
    ///
    /// # Errors
    /// Reports a datastore or vault error.
    fn tenant_webhook_secret(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<SecretBytes>>> + Send;

    /// Reads public installation metadata (`external_account_id`, `webhook_id`,
    /// `api_domain`) for dynamic webhook verification.
    ///
    /// # Errors
    /// Reports a datastore error while reading `app.connections`.
    fn install_webhook_context(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<InstallWebhookContext>>> + Send;

    /// Fetches a provider's cached regional RS256 JWKS key set.
    fn webhook_jwks(
        &self,
        url: &str,
        force_refresh: bool,
    ) -> impl Future<Output = Result<Arc<JwkKeySet>, JwksFetchError>> + Send;

    /// This organization's connection to `provider`, or nothing.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open. Every shape that is not a landed grant is `Ok(None)`.
    fn connection(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<Connection>>> + Send;

    /// Every published app, with what this deployment and this organization hold.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn catalogue(
        &self,
        admin: Option<&Uuid7>,
        tenant: &Uuid7,
    ) -> impl Future<Output = AppResult<Vec<Catalogued>>> + Send;

    /// Published apps with this organization's landed connections alongside its
    /// configured MCP servers, read on one connection without checking platform
    /// provisioning.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn access_inventory(
        &self,
        tenant: &Uuid7,
    ) -> impl Future<Output = AppResult<(Vec<Catalogued>, Vec<McpServerRecord>)>> + Send;

    /// Forgets this organization's connection to `provider`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a vault that refused the
    /// delete. A tenant holding no handle is [`Forgotten::AlreadyAbsent`].
    fn forget(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Forgotten>> + Send;

    /// The bot this organization's grant for `provider` speaks as: its token and
    /// the user id the provider knows it by.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open. Every shape that is not a landed grant carrying a token is
    /// `Ok(None)`.
    fn bot_identity(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<BotIdentity>>> + Send;

    /// Reads a Slack `thread` back with the bot's `token`: the parent and the
    /// latest replies, under one deadline.
    ///
    /// Takes the token rather than a workspace so nothing here can open a
    /// pool connection: the caller loaded it with [`Self::bot_identity`] and
    /// the connection went back before this is entered.
    ///
    /// # Errors
    /// The [`Unavailable`] reason the read failed for, which the caller tells
    /// the fleet in the thread's place rather than refusing the mention.
    fn thread(
        &self,
        token: &SecretString,
        thread: &Thread,
    ) -> impl Future<Output = AppResult<Replies, Unavailable>> + Send;

    /// Returns the workspace remote HTTP MCP server store and live prober.
    fn mcp(&self) -> McpServers;
}
