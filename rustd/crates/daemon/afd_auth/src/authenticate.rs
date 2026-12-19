//! Total credential routing across runner tokens, provider API keys, and OIDC tokens.
//!
//! Dispatch is an exhaustive `match` on [`CredentialKind`] rather than a runtime
//! registry: adding a credential class fails the build until it is wired here,
//! preventing silent 401 wiring bugs in production.

use af_core::lower_hex;

use crate::api_key::{ApiKeyVerifier, ApiKeyVerifyError, NoApiKeyVerifier};
use crate::capability::CapabilitySource;
use crate::credential::{CredentialKind, Presented, RUNNER_TOKEN_PREFIX, TENANT_API_KEY_PREFIX};
use crate::directory::{CredentialDirectory, Digest, Liveness};
use crate::error::{Error, Result};
use crate::plane::Plane;
use crate::principal::{Person, PersonCredential, Principal, Runner};
use crate::scope::{ScopeSet, parse_claim};
use crate::verifier::{NoVerifier, TokenVerifier, VerifyError};

/// Hex characters in a minted runner token body (`32` random bytes as lower-hex).
const RUNNER_BODY_HEX_LEN: usize = crate::minted::TOKEN_RANDOM_BYTES * 2;

/// Whether `presented` has a valid `agt_r` runner token shape: exact length
/// and lower-case hexadecimal body.
fn is_valid_runner_shape(presented: &Presented) -> bool {
    let raw = presented.expose().as_bytes();
    raw.len() == RUNNER_TOKEN_PREFIX.len() + RUNNER_BODY_HEX_LEN
        && raw
            .iter()
            .skip(RUNNER_TOKEN_PREFIX.len())
            .all(|byte| lower_hex::is_digit(char::from(*byte)))
}

/// The credential classes a group of routes accepts, and what proves them.
///
/// `V` defaults to [`NoVerifier`] and `K` defaults to [`NoApiKeyVerifier`] so a
/// deployment without an identity provider names no extra types while runner
/// tokens continue authenticating against Postgres.
#[derive(Debug, Clone)]
pub struct Registry<D, C, V = NoVerifier, K = NoApiKeyVerifier> {
    plane: Plane,
    directory: D,
    capabilities: C,
    verifier: V,
    api_keys: K,
}

impl<D, C, V> Registry<D, C, V, NoApiKeyVerifier>
where
    D: CredentialDirectory,
    C: CapabilitySource,
    V: TokenVerifier,
{
    /// Builds a plane registry with no external API-key verifier configured.
    pub const fn new(plane: Plane, directory: D, capabilities: C, verifier: V) -> Self {
        Self {
            plane,
            directory,
            capabilities,
            verifier,
            api_keys: NoApiKeyVerifier,
        }
    }
}

impl<D, C, V, K> Registry<D, C, V, K>
where
    D: CredentialDirectory,
    C: CapabilitySource,
    V: TokenVerifier,
    K: ApiKeyVerifier,
{
    /// Builds a plane registry with an external API-key verifier.
    pub const fn with_api_keys(
        plane: Plane,
        directory: D,
        capabilities: C,
        verifier: V,
        api_keys: K,
    ) -> Self {
        Self {
            plane,
            directory,
            capabilities,
            verifier,
            api_keys,
        }
    }

    /// Authenticates a whole `Authorization` header value.
    ///
    /// # Errors
    /// The plane's own refusal when the header is absent, not a `Bearer`, or
    /// carries a blank token — indistinguishable from a wrong-class credential.
    pub async fn authenticate_header(&self, header: &str) -> Result<Principal> {
        let presented = Presented::from_authorization(header).map_err(|_blank| self.refusal())?;
        self.authenticate(&presented).await
    }

    /// Authenticates a credential already parsed out of its header.
    ///
    /// # Errors
    /// [`Error`], carrying the registry code and the client-visible detail.
    pub async fn authenticate(&self, presented: &Presented) -> Result<Principal> {
        let kind = CredentialKind::of(presented);
        if !self.plane.admits(kind) {
            return Err(self.refusal());
        }
        match kind {
            CredentialKind::RunnerToken => self.authenticate_runner(presented).await,
            CredentialKind::TenantApiKey => self.authenticate_api_key(presented).await,
            CredentialKind::OidcSessionToken => self.authenticate_token(presented).await,
        }
    }

    /// How this plane refuses something it will not consider.
    const fn refusal(&self) -> Error {
        self.plane.refusal()
    }

    /// Authenticates an `agt_r` runner token against `runner.runners`.
    async fn authenticate_runner(&self, presented: &Presented) -> Result<Principal> {
        if !is_valid_runner_shape(presented) {
            return Err(Error::InvalidRunnerToken);
        }
        let digest = Digest::of(presented);
        let record = self
            .directory
            .resolve_runner(&digest)
            .await?
            .ok_or(Error::InvalidRunnerToken)?;
        match record.live {
            Liveness::Live => Ok(Principal::Runner(Runner::new(
                record.runner,
                record.degraded,
            ))),
            Liveness::Paused => Err(Error::RunnerPaused),
            Liveness::Revoked => Err(Error::RunnerStateBlocked),
        }
    }

    /// Authenticates an `ak_` provider-issued API key, resolving tenant and
    /// live capabilities for its owner subject.
    async fn authenticate_api_key(&self, presented: &Presented) -> Result<Principal> {
        if presented.expose().len() <= TENANT_API_KEY_PREFIX.len() {
            return Err(Error::InvalidOrMissingToken);
        }
        let verified = self
            .api_keys
            .verify_api_key(presented)
            .await
            .map_err(Self::map_api_key_error)?;
        let Some(tenant) = self.directory.resolve_subject(&verified.subject).await? else {
            return Err(Error::InvalidOrMissingToken);
        };
        let scopes = self.capabilities.capabilities(&verified.subject).await?;
        Ok(Principal::Person(Person::new(
            PersonCredential::TenantApiKey,
            tenant,
            verified.subject,
            scopes,
        )))
    }

    /// Authenticates an OIDC JWT: either a browser session token (whose tenant
    /// and scopes ride on the JWT) or a CLI OAuth `id_token` (whose tenant and
    /// live scopes resolve from `identity.users` and the capability source).
    async fn authenticate_token(&self, presented: &Presented) -> Result<Principal> {
        let claims = match self.verifier.verify(presented).await {
            Ok(claims) => claims,
            Err(err) => return Err(Self::redact(err, self.refusal())),
        };
        if claims.is_cli_oauth {
            let Some(tenant) = self.directory.resolve_subject(&claims.subject).await? else {
                return Err(self.refusal());
            };
            let scopes = self.capabilities.capabilities(&claims.subject).await?;
            return Ok(Principal::Person(Person::new(
                PersonCredential::CliSession,
                tenant,
                claims.subject,
                scopes,
            )));
        }
        let scopes = claims
            .scope_claim
            .as_deref()
            .map_or(ScopeSet::EMPTY, parse_claim);
        let tenant = claims.tenant.ok_or_else(|| self.refusal())?;
        Ok(Principal::Person(Person::new(
            PersonCredential::SessionToken {
                workspace_scope: claims.workspace_scope,
            },
            tenant,
            claims.subject,
            scopes,
        )))
    }

    /// Maps an external API-key verification failure into the client-visible error.
    const fn map_api_key_error(err: ApiKeyVerifyError) -> Error {
        match err {
            ApiKeyVerifyError::Revoked => Error::TenantKeyRevoked,
            ApiKeyVerifyError::Expired => Error::TokenExpired,
            ApiKeyVerifyError::Unavailable => Error::Unavailable,
            ApiKeyVerifyError::Invalid | ApiKeyVerifyError::NotConfigured => {
                Error::InvalidOrMissingToken
            }
        }
    }

    /// Turns a verifier's honest account into what a client is told.
    const fn redact(err: VerifyError, fallback: Error) -> Error {
        match err {
            VerifyError::Expired => Error::TokenExpired,
            _ if err.is_provider_fault() => Error::Unavailable,
            _ => fallback,
        }
    }
}
