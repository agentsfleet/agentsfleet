//! Self-hosted Rauthy identity backend (`IDENTITY_PROVIDER=rauthy`).

pub mod api_keys;
pub mod credentials;
pub mod provider_claims;

use std::sync::Arc;

use afd_identity::{HttpKeySet, JwksVerifier, ProviderCapabilities, UserInfoClient};
use afd_tenant::signup::Signups;

pub use self::api_keys::RauthyApiKeys;
pub use self::credentials::RauthyCredentials;
pub use self::provider_claims::RauthyClaims;
use super::backend::{IdentityBackend, IdentityBootContext, build_key_set, verifier_config};
use super::{
    ApiKeysBackend, Capabilities, Directory, NoWriteback, ResolvedIdentity, Sessions,
    SignupWriteback,
};
use crate::error::BootFailure;

/// Self-hosted Rauthy provider plugin: discovers OIDC endpoints, primes JWKS at
/// boot, and wires [`RauthyClaims`], [`RauthyCredentials`], and [`RauthyApiKeys`].
#[derive(Debug, Clone, Copy, Default)]
pub struct RauthyBackend;

impl IdentityBackend for RauthyBackend {
    async fn boot(&self, ctx: IdentityBootContext<'_>) -> Result<ResolvedIdentity, BootFailure> {
        let identity = ctx.identity;
        let timing = ctx.timing;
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
        let verifier = Arc::new(JwksVerifier::new(
            key_set,
            verifier_config(identity, timing),
            Arc::new(af_core::clock::SystemClock),
        ));
        verifier.prime().await?;

        let signups = Signups::new(ctx.database.clone(), ctx.entropy.clone());
        Ok(ResolvedIdentity {
            capabilities: Capabilities::Rauthy(Box::new(ProviderCapabilities::new(
                RauthyClaims::new(signups),
                Arc::new(af_core::clock::SystemClock),
            ))),
            sessions: Sessions::Jwks(verifier),
            signup_writeback: SignupWriteback::Unconfigured(NoWriteback),
            api_keys: ApiKeysBackend::Rauthy(RauthyApiKeys::new(
                ctx.database.clone(),
                ctx.entropy.clone(),
            )),
            directory: Some(Directory::Rauthy(RauthyCredentials::new(
                ctx.database.clone(),
                ctx.entropy,
                userinfo,
            ))),
        })
    }
}
