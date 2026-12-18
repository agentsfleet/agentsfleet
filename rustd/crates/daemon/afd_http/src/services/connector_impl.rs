//! Production [`WorkspaceConnectors`] implementation backed by [`Connectors`].

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::secret::{SecretBytes, SecretString};
use afd_connector::grant::BotIdentity;
use afd_connector::mcp::McpServers;
use afd_connector::slack::{Replies, Thread, Unavailable};
use afd_connector::{
    Catalogued, Connection, Connectors, Finishing, Forgotten, InstallWebhookContext,
    JwksFetchError, Landed, Provider, Rejected, Result as ConnectorResult, Spent, Started,
    Starting, Verified,
};
use afd_identity::JwkKeySet;
use jiff::Timestamp;

use super::WorkspaceConnectors;

impl WorkspaceConnectors for Connectors {
    fn start(
        &self,
        starting: Starting<'_>,
        now: Timestamp,
    ) -> impl Future<Output = ConnectorResult<Started>> + Send {
        Self::start(self, starting, now)
    }

    fn verify(
        &self,
        provider: Provider,
        secret: &SecretBytes,
        presented: &str,
        subject: &str,
        now: Timestamp,
    ) -> Result<Verified, Rejected> {
        Self::verify(self, provider, secret, presented, subject, now)
    }

    fn spend(
        &self,
        provider: Provider,
        verified: &Verified,
    ) -> impl Future<Output = ConnectorResult<Option<Spent>>> + Send {
        Self::spend(self, provider, verified)
    }

    fn finish(
        &self,
        finishing: Finishing<'_>,
        now: Timestamp,
    ) -> impl Future<Output = ConnectorResult<Landed>> + Send {
        Self::finish(self, finishing, now)
    }

    fn signing_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Option<SecretBytes>>> + Send {
        Self::signing_secret(self, admin, provider)
    }

    fn app_client_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Option<SecretBytes>>> + Send {
        Self::app_client_secret(self, admin, provider)
    }

    fn workspace_webhook_secret(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Option<SecretBytes>>> + Send {
        Self::workspace_webhook_secret(self, workspace, provider)
    }

    fn install_webhook_context(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Option<InstallWebhookContext>>> + Send {
        Self::install_webhook_context(self, workspace, provider)
    }

    fn webhook_jwks(
        &self,
        url: &str,
        force_refresh: bool,
    ) -> impl Future<Output = Result<Arc<JwkKeySet>, JwksFetchError>> + Send {
        Self::webhook_jwks(self, url, force_refresh)
    }

    fn connection(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Option<Connection>>> + Send {
        Self::connection(self, workspace, provider)
    }

    fn catalogue(
        &self,
        admin: Option<&Uuid7>,
        workspace: &Uuid7,
    ) -> impl Future<Output = ConnectorResult<Vec<Catalogued>>> + Send {
        Self::catalogue(self, admin, workspace)
    }

    fn forget(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Forgotten>> + Send {
        Self::forget(self, workspace, provider)
    }

    fn bot_identity(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = ConnectorResult<Option<BotIdentity>>> + Send {
        Self::bot_identity(self, workspace, provider)
    }

    fn thread(
        &self,
        token: &SecretString,
        thread: &Thread,
    ) -> impl Future<Output = ConnectorResult<Replies, Unavailable>> + Send {
        Self::thread(self, token, thread)
    }

    fn post_slack_ephemeral(
        &self,
        token: &SecretString,
        channel: &str,
        user: &str,
        text: &str,
    ) -> impl Future<Output = ()> + Send {
        Self::post_slack_ephemeral(self, token, channel, user, text)
    }

    fn mcp(&self) -> McpServers {
        Self::mcp(self)
    }
}
