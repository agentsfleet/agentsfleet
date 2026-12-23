//! Outbound credential resolution seam (`M269_002` §2).
//!
//! Every outbound poster loads its bearer token and site/org metadata through
//! [`TokenSource`] BEFORE opening any vendor socket so no Postgres pool
//! connection rides an external HTTP call.

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_connector::{Grants, Provider, webhook_reg};

/// Resolved bearer token and provider routing metadata ready for one outbound call.
#[derive(Debug)]
pub struct OutboundAuth {
    /// Short-lived or long-lived bearer token, zeroed on drop.
    pub token: SecretString,
    /// Jira Cloud site identifier, when recorded on the grant.
    pub cloud_id: Option<String>,
    /// Zoho Desk organization identifier, when recorded on the grant.
    pub org_id: Option<String>,
    /// Regional vendor API base (for example Zoho Desk's `api_domain`).
    pub api_base: Option<String>,
}

/// Outcome of resolving outbound credentials for `(workspace, fleet, provider)`.
#[derive(Debug)]
pub enum TokenLookup {
    /// Ready to spend on an outbound vendor call.
    Ready(OutboundAuth),
    /// Transient store or mint failure; worth retrying on the backoff schedule.
    Retryable(&'static str),
    /// Missing/restricted/unconfigured access; retrying cannot succeed.
    Permanent(&'static str),
}

/// Resolves outbound bearer credentials for one workspace, optional fleet, and provider.
pub trait TokenSource: Send + Sync {
    /// Loads or mints a bearer token for `(workspace, provider)` and releases
    /// any database connection before returning. When `fleet` is `Some`, refuses
    /// delivery if that fleet explicitly restricted `provider`.
    fn resolve(
        &self,
        workspace: &Uuid7,
        fleet: Option<&Uuid7>,
        provider: Provider,
    ) -> impl Future<Output = TokenLookup> + Send;
}

/// Direct-vault token source reading landed grant handles without an external
/// OAuth refresh exchange (used by tests and grants carrying direct tokens).
impl TokenSource for Grants {
    async fn resolve(
        &self,
        workspace: &Uuid7,
        _fleet: Option<&Uuid7>,
        provider: Provider,
    ) -> TokenLookup {
        let handle = match self.grant_handle(workspace, provider).await {
            Ok(Some(handle)) => handle,
            Ok(None) => return TokenLookup::Permanent("connector_grant_missing"),
            Err(_store) => return TokenLookup::Retryable("connector_grant_load_failed"),
        };
        let Some(token) = handle.direct_token() else {
            return TokenLookup::Permanent("connector_token_missing");
        };
        TokenLookup::Ready(OutboundAuth {
            token,
            cloud_id: handle.field("cloud_id").map(str::to_owned),
            org_id: handle.field(webhook_reg::HANDLE_ORG_ID).map(str::to_owned),
            api_base: handle
                .field(webhook_reg::HANDLE_API_DOMAIN)
                .map(str::to_owned),
        })
    }
}
