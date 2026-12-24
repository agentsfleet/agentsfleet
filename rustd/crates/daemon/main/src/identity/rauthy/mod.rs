//! Self-hosted Rauthy identity provider (`IDENTITY_PROVIDER=rauthy`).

pub mod api_keys;
pub mod provider_claims;

use std::sync::Arc;

use af_core::id::Uuid7;
use af_core::paging::Page;
use af_crypto::entropy::Entropy;
use afd_api_ingress::services::SignupMetadata;
use afd_api_tenant::services::TenantKeys;
use afd_auth::account::{AccountResolver, SubjectContext};
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::capability::CapabilitySource;
use afd_auth::credential::Presented;
use afd_auth::error::Unavailable;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::{TokenVerifier, VerifiedClaims, VerifyError};
use afd_db::Db;
use afd_identity::{
    HttpKeySet, JwksVerifier, MetadataUnwritten, ProviderCapabilities, UserInfoClient,
};
use afd_state::Credentials;
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::signup::Signups;
use jiff::Timestamp;

pub use self::api_keys::RauthyApiKeys;
pub use self::provider_claims::RauthyClaims;
use super::IdentityService;
use super::oidc::{Timing, build_key_set, verifier_config};
use super::provisioning::{OidcProfiles, ProvisioningAccounts};
use crate::error::BootFailure;
use crate::preflight::IdentityConfig;

/// Live self-hosted Rauthy provider owning its first-login provisioning account
/// resolver, Postgres capability cache, primed JWKS verifier, and Postgres
/// API-key store.
#[derive(Debug)]
pub struct Rauthy {
    accounts: ProvisioningAccounts<Credentials, OidcProfiles>,
    capabilities: ProviderCapabilities<RauthyClaims>,
    sessions: JwksVerifier<HttpKeySet>,
    api_keys: RauthyApiKeys,
}

impl Rauthy {
    /// Discovers Rauthy's `OpenID` Connect metadata, primes its signing keys,
    /// and constructs a live self-hosted [`Rauthy`] provider.
    ///
    /// # Errors
    /// Returns [`BootFailure::Identity`] if discovery or JWKS priming fails.
    pub async fn open(
        identity: &IdentityConfig,
        timing: Timing,
        database: &Db,
        entropy: Entropy,
    ) -> Result<Self, BootFailure> {
        let discovery = afd_identity::discover(
            &identity.issuer,
            timing.key_set_timeout,
            &identity.transport,
        )
        .await;
        let resolved_jwks = match identity.jwks_url.as_deref().map(str::trim) {
            Some(explicit) if !explicit.is_empty() => explicit.to_owned(),
            _ => match &discovery {
                Ok(doc) => doc.jwks_uri.to_string(),
                Err(err) => return Err((*err).into()),
            },
        };
        let userinfo = discovery
            .ok()
            .and_then(|doc| doc.userinfo_endpoint)
            .and_then(|url| {
                UserInfoClient::new(url, timing.provider_timeout, &identity.transport)
                    .inspect_err(|_err| {
                        let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
                        tracing::warn!(error_code, event = "oidc_userinfo_client_unavailable");
                    })
                    .ok()
            });
        let key_set: HttpKeySet = build_key_set(identity, resolved_jwks, timing.key_set_timeout)?;
        let sessions = JwksVerifier::new(
            key_set,
            verifier_config(identity, timing),
            Arc::new(af_core::clock::SystemClock),
        );
        sessions.prime().await?;

        let signups = Signups::new(database.clone(), entropy.clone());
        let accounts = ProvisioningAccounts::new(
            Credentials::new(database.clone()),
            OidcProfiles::new(userinfo),
            signups.clone(),
        );
        Ok(Self {
            accounts,
            capabilities: ProviderCapabilities::new(
                RauthyClaims::new(signups),
                Arc::new(af_core::clock::SystemClock),
            ),
            sessions,
            api_keys: RauthyApiKeys::new(database.clone(), entropy),
        })
    }
}

impl AccountResolver for Rauthy {
    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        self.accounts.resolve_subject(subject).await
    }

    async fn resolve_account(&self, ctx: SubjectContext<'_>) -> Result<Option<Uuid7>, Unavailable> {
        self.accounts.resolve_account(ctx).await
    }
}

impl CapabilitySource for Rauthy {
    async fn capabilities(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        self.capabilities.capabilities(subject).await
    }
}

impl TokenVerifier for Rauthy {
    async fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> Result<VerifiedClaims, VerifyError> {
        self.sessions.verify(plane, presented).await
    }
}

impl ApiKeyVerifier for Rauthy {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        self.api_keys.verify_api_key(presented).await
    }
}

impl TenantKeys for Rauthy {
    async fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> afd_tenant::Result<Revealed> {
        self.api_keys.mint(request, now).await
    }

    async fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> afd_tenant::Result<Listing> {
        self.api_keys.list(subject, page).await
    }

    async fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        intent: Deactivation,
    ) -> afd_tenant::Result<Revoked> {
        self.api_keys.revoke(subject, key, intent).await
    }

    async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> afd_tenant::Result<()> {
        self.api_keys.delete(subject, key).await
    }
}

impl SignupMetadata for Rauthy {
    fn write_signup(
        &self,
        _subject: &Subject,
        _tenant_id: &str,
        _scopes: &str,
    ) -> impl Future<Output = Result<(), MetadataUnwritten>> + Send {
        std::future::ready(Err(MetadataUnwritten::Unreachable))
    }
}

impl IdentityService for Rauthy {
    fn is_configured(&self) -> bool {
        true
    }

    async fn evict_subject(&self, subject: &Subject) {
        self.capabilities.evict(subject).await;
    }
}
