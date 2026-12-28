//! Production [`WorkspaceApps`] implementation backed by [`Apps`].

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::secret::{SecretBytes, SecretString};
use afd_app::grant::BotIdentity;
use afd_app::mcp::{McpServerRecord, McpServers};
use afd_app::slack::{Replies, Thread, Unavailable};
use afd_app::{
    Apps, Catalogued, Connection, Finishing, Forgotten, InstallWebhookContext, JwksFetchError,
    Landed, Provider, Rejected, Result as AppResult, Spent, Started, Starting, Verified,
};
use afd_identity::JwkKeySet;
use jiff::Timestamp;

use super::WorkspaceApps;

impl WorkspaceApps for Apps {
    fn start(
        &self,
        starting: Starting<'_>,
        now: Timestamp,
    ) -> impl Future<Output = AppResult<Started>> + Send {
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
    ) -> impl Future<Output = AppResult<Option<Spent>>> + Send {
        Self::spend(self, provider, verified)
    }

    fn finish(
        &self,
        finishing: Finishing<'_>,
        now: Timestamp,
    ) -> impl Future<Output = AppResult<Landed>> + Send {
        Self::finish(self, finishing, now)
    }

    fn signing_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<SecretBytes>>> + Send {
        Self::signing_secret(self, admin, provider)
    }

    fn app_client_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<SecretBytes>>> + Send {
        Self::app_client_secret(self, admin, provider)
    }

    fn tenant_webhook_secret(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<SecretBytes>>> + Send {
        Self::tenant_webhook_secret(self, tenant, provider)
    }

    fn install_webhook_context(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<InstallWebhookContext>>> + Send {
        Self::install_webhook_context(self, tenant, provider)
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
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<Connection>>> + Send {
        Self::connection(self, tenant, provider)
    }

    fn catalogue(
        &self,
        admin: Option<&Uuid7>,
        tenant: &Uuid7,
    ) -> impl Future<Output = AppResult<Vec<Catalogued>>> + Send {
        Self::catalogue(self, admin, tenant)
    }

    fn access_inventory(
        &self,
        tenant: &Uuid7,
    ) -> impl Future<Output = AppResult<(Vec<Catalogued>, Vec<McpServerRecord>)>> + Send {
        Self::access_inventory(self, tenant)
    }

    fn forget(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Forgotten>> + Send {
        Self::forget(self, tenant, provider)
    }

    fn bot_identity(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> impl Future<Output = AppResult<Option<BotIdentity>>> + Send {
        Self::bot_identity(self, tenant, provider)
    }

    fn thread(
        &self,
        token: &SecretString,
        thread: &Thread,
    ) -> impl Future<Output = AppResult<Replies, Unavailable>> + Send {
        Self::thread(self, token, thread)
    }

    fn mcp(&self) -> McpServers {
        Self::mcp(self)
    }
}
