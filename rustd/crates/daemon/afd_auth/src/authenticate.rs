//! Total credential routing across runner tokens, provider API keys, and OIDC
//! tokens, whose audience then says what each was issued for.
//!
//! Dispatch is an exhaustive `match` on [`CredentialKind`] rather than a runtime
//! registry: adding a credential class fails the build until it is wired here,
//! preventing silent 401 wiring bugs in production.

use af_core::id::Uuid7;
use af_core::lower_hex;

use crate::account::{AccountResolver, SubjectContext};
use crate::api_key::{ApiKeyVerifier, ApiKeyVerifyError, NoApiKeyVerifier};
use crate::capability::CapabilitySource;
use crate::credential::{CredentialKind, Presented, RUNNER_TOKEN_PREFIX, TENANT_API_KEY_PREFIX};
use crate::digest::Digest;
use crate::error::{Error, Result};
use crate::plane::Plane;
use crate::principal::{Person, PersonCredential, Principal, Runner};
use crate::runner::{Liveness, RunnerLookup};
use crate::scope::{ScopeSet, parse_claim};
use crate::scope_grant::{mcp_grant, narrowed};
use crate::verifier::{NoVerifier, TokenUse, TokenVerifier, VerifiedClaims, VerifyError};

/// Hex characters in a minted runner token body (`32` random bytes as lower-hex).
const RUNNER_BODY_HEX_LEN: usize = 64;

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
pub struct Registry<R, A, C, V = NoVerifier, K = NoApiKeyVerifier> {
    plane: Plane,
    runners: R,
    accounts: A,
    capabilities: C,
    verifier: V,
    api_keys: K,
}

impl<R, A, C, V> Registry<R, A, C, V, NoApiKeyVerifier>
where
    R: RunnerLookup,
    A: AccountResolver,
    C: CapabilitySource,
    V: TokenVerifier,
{
    /// Builds a plane registry with no external API-key verifier configured.
    pub const fn new(plane: Plane, runners: R, accounts: A, capabilities: C, verifier: V) -> Self {
        Self {
            plane,
            runners,
            accounts,
            capabilities,
            verifier,
            api_keys: NoApiKeyVerifier,
        }
    }
}

impl<R, A, C, V, K> Registry<R, A, C, V, K>
where
    R: RunnerLookup,
    A: AccountResolver,
    C: CapabilitySource,
    V: TokenVerifier,
    K: ApiKeyVerifier,
{
    /// Builds a plane registry with an external API-key verifier.
    pub const fn with_api_keys(
        plane: Plane,
        runners: R,
        accounts: A,
        capabilities: C,
        verifier: V,
        api_keys: K,
    ) -> Self {
        Self {
            plane,
            runners,
            accounts,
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
            .runners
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
        let Some(tenant) = self.accounts.resolve_subject(&verified.subject).await? else {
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

    /// Authenticates an OIDC JWT, by what it was issued for.
    ///
    /// A browser session carries its own tenant and scopes. A CLI `id_token`
    /// and an MCP grant carry neither: both resolve from `identity.users` and
    /// the capability source, and a grant then narrows what was found.
    async fn authenticate_token(&self, presented: &Presented) -> Result<Principal> {
        let claims = match self.verifier.verify(self.plane, presented).await {
            Ok(claims) => claims,
            Err(err) => return Err(Self::redact(err, self.refusal())),
        };
        let person = match claims.issued_for {
            TokenUse::BrowserSession => self.session(claims)?,
            TokenUse::CliIdentity => {
                let ctx = SubjectContext::cli(&claims.subject, claims.profile.as_ref(), presented);
                let (tenant, live) = self.resolve_live(ctx).await?;
                Person::new(PersonCredential::CliSession, tenant, claims.subject, live)
            }
            TokenUse::McpGrant => {
                let granted = mcp_grant(claims.scope_claim.as_deref());
                let ctx = SubjectContext::mcp(
                    &claims.subject,
                    granted,
                    claims.profile.as_ref(),
                    presented,
                );
                let (tenant, live) = self.resolve_live(ctx).await?;
                Person::new(
                    PersonCredential::McpGrant { granted },
                    tenant,
                    claims.subject,
                    narrowed(live, granted),
                )
            }
        };
        Ok(Principal::Person(person))
    }

    /// A browser session, whose tenant and scopes ride on the token.
    fn session(&self, claims: VerifiedClaims) -> Result<Person> {
        let scopes = claims
            .scope_claim
            .as_deref()
            .map_or(ScopeSet::EMPTY, parse_claim);
        let tenant = claims.tenant.ok_or_else(|| self.refusal())?;
        Ok(Person::new(
            PersonCredential::SessionToken {
                workspace_scope: claims.workspace_scope,
            },
            tenant,
            claims.subject,
            scopes,
        ))
    }

    /// The home tenant and live capabilities of a token's subject.
    async fn resolve_live(&self, ctx: SubjectContext<'_>) -> Result<(Uuid7, ScopeSet)> {
        let Some(tenant) = self.accounts.resolve_account(ctx).await? else {
            return Err(self.refusal());
        };
        let live = self.capabilities.capabilities(ctx.subject).await?;
        Ok((tenant, live))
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
