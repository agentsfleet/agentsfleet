//! Verifying a session token: signature first, then the standard claims.
//!
//! # Order is a security property, not a style
//!
//! The signature is checked BEFORE any claim is read for a decision. A verifier
//! that trusted `iss` to pick a key, or refused on `exp` before checking the
//! signature, would be acting on an attacker-controlled payload. The only
//! pre-signature read is the header's `kid`, which selects a key from a set the
//! ISSUER published — an attacker naming a `kid` we do not hold gets
//! `KeyNotFound`, not a key of their choosing.
//!
//! `jsonwebtoken` owns JWS verification. The claim adapter retains the injected
//! clock, zero leeway, exact expiry boundary, and workspace confinement policy.

use std::sync::Arc;

use af_core::clock::Clock;
use afd_auth::credential::Presented;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::verifier::{TokenUse, TokenVerifier, VerifiedClaims, VerifyError};
use tracing::Instrument as _;

use crate::error::Result;
use crate::jwks::cache::{DEFAULT_TTL, KeyCache, REFRESH_MIN_INTERVAL, STALE_GRACE};
use crate::jwks::claims::{CLAIM_TENANT_ID, Claims};
use crate::jwks::key_set::SigningKey;
use crate::jwks::source::KeySetSource;
use crate::jwt::{Header, Segments, decode_segment};

/// What a deployment must agree with its identity provider about.
#[derive(Debug, Clone)]
pub struct VerifierConfig {
    /// The required `iss` claim. `OIDC_ISSUER`, and also the base the key-set
    /// URL is derived from, so the two can never name different providers.
    pub issuer: Box<str>,
    /// The required `aud` claim. `OIDC_AUDIENCE`, checked STRICTLY.
    ///
    /// Strictness is what makes a leaked token un-replayable against a sibling
    /// service: each service checks only its own audience, so cross-service
    /// replay is refused by the verifier rather than by application logic
    /// (`docs/AUTH.md` §Per-microservice JWT templates).
    pub audience: Box<str>,
    /// Optional public OAuth 2.0 `client_id` for CLI `id_token` verification
    /// (`[identity] client_id` / `OIDC_CLIENT_ID`).
    pub client_id: Option<Box<str>>,
    /// The MCP server's public address (`[mcp] resource_url`), which a token
    /// issued for it names as its audience. Unset admits no such token.
    pub mcp_resource: Option<Box<str>>,
    /// How long a fetched key set is served without asking again.
    pub ttl: std::time::Duration,
    /// How long past `ttl` a set is still served after a failed refetch.
    pub stale_grace: std::time::Duration,
    /// The shortest gap between two fetches.
    pub refresh_min_interval: std::time::Duration,
}

impl VerifierConfig {
    /// A configuration with the documented six-hour key-set lifetime.
    #[must_use]
    pub fn new(issuer: impl Into<Box<str>>, audience: impl Into<Box<str>>) -> Self {
        Self {
            issuer: issuer.into(),
            audience: audience.into(),
            client_id: None,
            mcp_resource: None,
            ttl: DEFAULT_TTL,
            stale_grace: STALE_GRACE,
            refresh_min_interval: REFRESH_MIN_INTERVAL,
        }
    }

    /// Configures the public OAuth 2.0 CLI `client_id` accepted for CLI `id_token`s.
    #[must_use]
    pub fn with_client_id(mut self, client_id: Option<Box<str>>) -> Self {
        self.client_id = client_id;
        self
    }

    /// Configures the MCP server's address, the audience of the tokens it takes.
    #[must_use]
    pub fn with_mcp_resource(mut self, resource: Option<Box<str>>) -> Self {
        self.mcp_resource = resource;
        self
    }
}

/// Verifies `RS256` and `EdDSA` signed tokens against an issuer's published key set.
#[derive(Debug)]
pub struct JwksVerifier<S> {
    cache: KeyCache<S>,
    clock: Arc<dyn Clock>,
    issuer: Box<str>,
    audience: Box<str>,
    client_id: Option<Box<str>>,
    mcp_resource: Option<Box<str>>,
}

impl<S: KeySetSource> JwksVerifier<S> {
    /// Builds a verifier over `source`.
    #[must_use]
    pub fn new(source: S, config: VerifierConfig, clock: Arc<dyn Clock>) -> Self {
        Self {
            cache: KeyCache::new(source, Arc::clone(&clock), &config),
            clock,
            issuer: config.issuer,
            audience: config.audience,
            client_id: config.client_id,
            mcp_resource: config.mcp_resource,
        }
    }

    /// Fetches the key set once, so boot can refuse a provider it cannot use.
    ///
    /// A boot check rather than a separate diagnostic command, because a key
    /// set with no key this daemon can verify against would otherwise
    /// 401 every OIDC session or CLI token while `ak_` API keys kept working — the
    /// "signed in, but nothing loads" signature `docs/AUTH.md` records.
    ///
    /// # Errors
    /// [`VerifyError::KeySetUnavailable`] when the provider is unreachable, the
    /// document does not parse, or it carries no usable key.
    /// A set with no usable key never reaches here: `JwkKeySet::parse` refuses
    /// the whole document in that case, so priming already failed. The check
    /// that would restate it is left out rather than written as a branch no
    /// input can take.
    pub async fn prime(&self) -> Result<(), VerifyError> {
        self.cache.prime().await?;
        Ok(())
    }

    /// The key-set source, for a test to count fetches against.
    #[must_use]
    pub const fn source(&self) -> &S {
        self.cache.source()
    }

    /// Verifies signature first, then returns the header and the raw claims.
    async fn verify_signed_claims(&self, token: &str) -> Result<(Header, Claims), VerifyError> {
        let segments = Segments::split(token)?;
        let header_raw = decode_segment(segments.header)?;
        let (header, kid) = Header::parse(&header_raw)?;

        let keys = self.cache.resolve(&kid).await?;
        let key = keys.find(&kid).ok_or(VerifyError::KeyNotFound)?;
        if key.alg() != header.signing_alg() {
            return Err(VerifyError::UnsupportedAlgorithm);
        }

        Ok((header, verify_claims(key, segments)?))
    }

    /// What `claims` were issued for, as `plane` reads their audience.
    ///
    /// The MCP server's address is checked first on every plane, and that is
    /// what keeps them apart. [`Plane::Mcp`] takes nothing without it. The
    /// others refuse anything with it, even a token that also names the API
    /// audience or the CLI's `client_id`, so no token is good on two planes.
    ///
    /// An app chooses the audience of the token it asks for, so one asked for in
    /// the CLI's name would carry everything the person holds. The other planes
    /// therefore refuse a token that says it is an access token, and one that
    /// names any client but the CLI as its holder.
    fn issued_for(
        &self,
        plane: Plane,
        header: &Header,
        claims: &Claims,
    ) -> Result<TokenUse, VerifyError> {
        let for_mcp = self
            .mcp_resource
            .as_deref()
            .is_some_and(|resource| claims.audience_contains(resource));
        match (plane, for_mcp) {
            (Plane::Mcp, true) => return Ok(TokenUse::McpGrant),
            (Plane::Mcp, false) | (Plane::Tenant | Plane::Runner, true) => {
                return Err(VerifyError::AudienceMismatch);
            }
            (Plane::Tenant | Plane::Runner, false) => {}
        }
        let holder = claims.client_id.as_deref();
        if header.is_access_token() || holder.is_some_and(|holder| !self.is_the_cli(holder)) {
            return Err(VerifyError::AudienceMismatch);
        }
        if claims.audience_contains(&self.audience) {
            return Ok(TokenUse::BrowserSession);
        }
        let for_cli = self
            .client_id
            .as_deref()
            .is_some_and(|client_id| claims.audience_contains(client_id));
        // A browser session puts its page in `azp`; an identity token, its client.
        let held_by_cli = claims.azp.as_deref().map_or_else(
            || !claims.has_multiple_audiences(),
            |holder| self.is_the_cli(holder),
        );
        if for_cli && held_by_cli {
            return Ok(TokenUse::CliIdentity);
        }
        Err(VerifyError::AudienceMismatch)
    }

    fn is_the_cli(&self, client: &str) -> bool {
        self.client_id.as_deref() == Some(client)
    }

    /// Checks `iss`, `aud` for `plane`, `exp`, `nbf`, and a non-empty `sub`.
    fn verify_standard_claims(
        &self,
        plane: Plane,
        header: &Header,
        claims: &Claims,
    ) -> Result<(Subject, TokenUse), VerifyError> {
        if claims.iss.as_deref() != Some(&*self.issuer) {
            return Err(VerifyError::IssuerMismatch);
        }
        let issued_for = self.issued_for(plane, header, claims)?;
        let now = self.clock.now().as_second();
        let exp = claims.exp.ok_or(VerifyError::MissingClaim)?;
        if exp <= now {
            return Err(VerifyError::Expired);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a Unix second count is far inside f64's exact-integer range; the widening exists to accept the non-integer NumericDate RFC 7519 permits"
        )]
        let now_seconds = now as f64;
        if claims.nbf.is_some_and(|nbf| nbf > now_seconds) {
            return Err(VerifyError::NotYetValid);
        }
        let sub = claims.sub.as_deref().ok_or(VerifyError::MissingClaim)?;
        let subject = Subject::new(sub).map_err(|_blank| VerifyError::MissingClaim)?;
        Ok((subject, issued_for))
    }

    /// The whole verification, in the order that makes the order matter.
    async fn verify_token(&self, plane: Plane, token: &str) -> Result<VerifiedClaims, VerifyError> {
        async {
            let (header, claims) = self.verify_signed_claims(token).await?;
            self.read_claims(plane, &header, &claims)
        }
        .instrument(tracing::info_span!("auth.jwt.verify"))
        .await
    }

    /// Checks the standard claims and lifts the ones this daemon acts on.
    fn read_claims(
        &self,
        plane: Plane,
        header: &Header,
        claims: &Claims,
    ) -> Result<VerifiedClaims, VerifyError> {
        let (subject, issued_for) = self.verify_standard_claims(plane, header, claims)?;
        let scope_claim = match issued_for {
            TokenUse::BrowserSession => return Self::read_session(subject, claims),
            TokenUse::CliIdentity => None,
            TokenUse::McpGrant => claims.granted_scopes().map(Into::into),
        };
        Ok(VerifiedClaims {
            subject,
            tenant: None,
            workspace_scope: None,
            scope_claim,
            issued_for,
            profile: claims.verified_profile(),
        })
    }

    /// Lifts the tenant, ceiling and scopes a browser session carries.
    fn read_session(subject: Subject, claims: &Claims) -> Result<VerifiedClaims, VerifyError> {
        let ceiling = claims.ceiling().inspect_err(|_unreadable| {
            let (event, message) = (
                "workspace_ceiling_unreadable",
                format_args!(
                    "a token carries a workspace ceiling this daemon cannot read; \
                     the token is refused rather than served without the confinement"
                ),
            );
            tracing::warn!(message, event);
        });

        Ok(VerifiedClaims {
            subject,
            tenant: claims.identifier(CLAIM_TENANT_ID),
            workspace_scope: ceiling?,
            scope_claim: claims.scopes.as_deref().map(Into::into),
            issued_for: TokenUse::BrowserSession,
            profile: claims.verified_profile(),
        })
    }
}

impl<S: KeySetSource> TokenVerifier for JwksVerifier<S> {
    fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedClaims, VerifyError>> + Send {
        let token = presented.clone();
        async move { self.verify_token(plane, token.expose()).await }
    }
}

/// Verify before parsing claims, then pass every policy check to `read_claims`.
fn verify_claims(key: &SigningKey, segments: Segments<'_>) -> Result<Claims, VerifyError> {
    let signing_input = format!("{}.{}", segments.header, segments.payload);
    let verified = jsonwebtoken::crypto::verify(
        segments.signature,
        signing_input.as_bytes(),
        &key.decoding_key,
        key.alg().to_jsonwebtoken(),
    )
    .map_err(|_invalid_encoding| VerifyError::Malformed)?;
    if !verified {
        return Err(VerifyError::SignatureInvalid);
    }

    let payload = decode_segment(segments.payload)?;
    af_core::json::object_from_slice(&payload).map_err(|_invalid| VerifyError::Malformed)
}
