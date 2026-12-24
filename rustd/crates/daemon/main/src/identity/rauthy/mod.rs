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
    capabilities: ProviderCapabilities<RauthyClaims<Credentials>>,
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
            .and_then(|url| build_userinfo(url, timing.provider_timeout, &identity.transport));
        let key_set: HttpKeySet = build_key_set(identity, resolved_jwks, timing.key_set_timeout)?;
        let sessions = JwksVerifier::new(
            key_set,
            verifier_config(identity, timing),
            Arc::new(af_core::clock::SystemClock),
        );
        sessions.prime().await?;

        let credentials = Credentials::new(database.clone());
        let signups = Signups::new(database.clone(), entropy.clone());
        let accounts =
            ProvisioningAccounts::new(credentials.clone(), OidcProfiles::new(userinfo), signups);
        Ok(Self {
            accounts,
            capabilities: ProviderCapabilities::new(
                RauthyClaims::new(credentials),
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

fn build_userinfo(
    url: Box<str>,
    timeout: std::time::Duration,
    transport: &afd_identity::Transport,
) -> Option<UserInfoClient> {
    UserInfoClient::new(url, timeout, transport)
        .inspect_err(|_err| {
            let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
            tracing::warn!(error_code, event = "oidc_userinfo_client_unavailable");
        })
        .ok()
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test fixture values are static and valid"
)]
mod tests {
    use af_crypto::entropy::Entropy;
    use afd_api_ingress::services::SignupMetadata as _;
    use afd_auth::principal::Subject;
    use afd_identity::MetadataUnwritten;
    use base64::Engine as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use crate::identity::{Identity, Timing};
    use crate::preflight::{IdentityConfig, IdentityProvider};

    async fn spawn_loopback_oidc() -> (String, tokio::task::JoinHandle<()>) {
        let signer = af_crypto::signature::testing::Ed25519Signer::generate();
        let x = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signer.public_key_bytes());
        let jwks = format!(
            "{{\"keys\":[{{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"alg\":\"EdDSA\",\"use\":\"sig\",\"kid\":\"k1\",\"x\":\"{x}\"}}]}}"
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let origin = format!("http://{}", listener.local_addr().expect("addr"));
        let disc = serde_json::json!({
            "issuer": origin,
            "jwks_uri": format!("{origin}/certs"),
            "userinfo_endpoint": format!("{origin}/userinfo"),
        })
        .to_string();
        let task = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut req = Vec::new();
                let mut b = [0_u8; 1];
                while s.read_exact(&mut b).await.is_ok() {
                    req.push(b[0]);
                    if req.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let body = if String::from_utf8_lossy(&req).contains("/certs") {
                    &jwks
                } else {
                    &disc
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                drop(s.write_all(resp.as_bytes()).await);
                drop(s.shutdown().await);
            }
        });
        (origin, task)
    }

    #[tokio::test]
    async fn rauthy_identity_open_evict_and_write_signup_work_against_loopback_oidc() {
        let (origin, server) = spawn_loopback_oidc().await;
        let cfg = IdentityConfig {
            provider: IdentityProvider::Rauthy,
            issuer: origin.into(),
            audience: "agentsfleet".into(),
            client_id: Some("agentsfleet-cli".into()),
            mcp: None,
            jwks_url: None,
            transport: afd_identity::Transport::Direct,
        };
        let db = afd_db::test_util::unreachable_db();
        let identity = Identity::open(&cfg, Timing::default(), &db, Entropy::new())
            .await
            .expect("rauthy identity opens");
        server.await.expect("stub completes");

        let subject = Subject::new("usr_rauthy_unit").expect("subject");
        assert!(identity.is_configured());
        identity.evict_subject(&subject).await;
        assert_eq!(
            identity
                .write_signup(&subject, "tn_fixture", "fleet:admin")
                .await,
            Err(MetadataUnwritten::Unreachable)
        );
        assert!(
            super::build_userinfo(
                "http://remote.example.test/userinfo".into(),
                std::time::Duration::from_secs(1),
                &afd_identity::Transport::Direct,
            )
            .is_none()
        );
    }
}
