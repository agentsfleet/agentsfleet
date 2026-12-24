//! Verifying a signed session token, behind a seam.
//!
//! The token path differs from every other class in one way that shapes this
//! module: the capability claim rides ON the token. There is no second question
//! to ask, so [`VerifiedClaims`] carries the claim string and the OIDC path
//! never consults a [`crate::capability::CapabilitySource`].
//!
//! # Why the errors are a different type from `Error`
//!
//! A verifier reports what went wrong with a token; the authenticator decides
//! what a caller is told. Those are different jobs, and collapsing them would
//! put the "which failure leaks what" decision inside every verifier
//! implementation instead of in one place. [`VerifyError`] is the honest
//! account; [`crate::error::Error`] is the redacted one, and
//! `OidcFlow` is the single boundary between them.
//!
//! Two mappings there are worth naming:
//!
//! - **Expiry survives** as its own code. It leaks nothing — the holder already
//!   proved possession of a validly-signed token — and the remedy differs.
//! - **A key-set failure becomes `Unavailable`, not a rejection.**
//!   [`VerifyError::KeySetUnavailable`] answers `UZ-AUTH-004`, because a
//!   provider outage is not evidence about the caller's token.

use crate::credential::Presented;
use crate::plane::Plane;

/// What a signed token was issued for, decided by its audience.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenUse {
    /// A browser session. Its tenant and scopes ride on the token.
    BrowserSession,
    /// A CLI OAuth 2.0 `id_token` (`aud == client_id`), whose tenant and live
    /// scopes resolve from `identity.users` and the capability provider.
    CliIdentity,
    /// An access token a person granted an AI app, issued for the MCP server.
    /// The person resolves as for the CLI, and the token narrows what they hold.
    McpGrant,
}

/// Verified email and optional display name lifted from an OIDC token or
/// `/userinfo` response when `email_verified` is explicitly `true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedProfile {
    /// Verified email address for the subject.
    pub email: Box<str>,
    /// Optional human-readable display name.
    pub display_name: Option<Box<str>>,
}

/// What a token said, once its signature and standard claims checked out.
///
/// Only the fields this daemon acts on. `afd_identity`'s `JwksVerifier` checks
/// the issuer and audience claims and never constructs them here, so nothing
/// downstream can log them. It reads no organisation claim at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedClaims {
    /// The `sub` claim — the provider's identifier for the person.
    pub subject: crate::principal::Subject,
    /// The tenant claim, absent on a token minted before a tenant exists.
    pub tenant: Option<af_core::id::Uuid7>,
    /// The `workspace_id` claim, the only ceiling any credential can carry.
    pub workspace_scope: Option<af_core::id::Uuid7>,
    /// The raw space-delimited claim that names scopes, absent when the token
    /// carries none: `scopes` on a browser session, and the standard `scope` on
    /// an MCP grant. Left unparsed so [`crate::scope::parse_claim`] and
    /// [`crate::scope_grant::mcp_grant`] stay the only places a claim becomes a
    /// capability set.
    pub scope_claim: Option<Box<str>>,
    /// What the token was issued for.
    pub issued_for: TokenUse,
    /// Verified OIDC profile claims when present (`email_verified == true`).
    pub profile: Option<VerifiedProfile>,
}

/// Why a token was not accepted.
///
/// Finer-grained than what a client is told, on purpose — see the module note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VerifyError {
    /// The value is not three base64url segments separated by dots.
    #[error("token is not a well-formed JWT")]
    Malformed,
    /// The header names an algorithm this daemon does not accept.
    ///
    /// Only `RS256` and `EdDSA` (`Ed25519`). Notably this refuses `none` and
    /// symmetric algorithms (`HS256`), defeating algorithm-confusion attacks by
    /// allowlist rather than blocklist.
    #[error("unsupported signing algorithm")]
    UnsupportedAlgorithm,
    /// The header carries no `kid`, so no key can be selected.
    #[error("token header carries no key id")]
    MissingKeyId,
    /// The key set has no key under that `kid`, after a refresh.
    #[error("no signing key matches the token's key id")]
    KeyNotFound,
    /// The signature does not verify against the selected key.
    #[error("token signature is invalid")]
    SignatureInvalid,
    /// A required standard claim is absent.
    #[error("token is missing a required claim")]
    MissingClaim,
    /// A claim that NARROWS this token's authority is present but unreadable.
    ///
    /// Deliberately NOT [`Self::MissingClaim`]. An absent ceiling means no
    /// ceiling, which is the permissive default every token in service relies
    /// on; a ceiling that is present and unreadable is a restriction someone
    /// applied that this daemon cannot apply. Giving the two the same variant
    /// would let the second be handled as the first, which grants the access
    /// the restriction existed to withhold and reports nothing.
    #[error("token carries an unreadable authority-narrowing claim")]
    UnreadableCeiling,
    /// The `nbf` claim is in the future — the token is not valid yet.
    ///
    /// Separate from [`Self::Expired`] because the two bound opposite ends of
    /// a token's life and an operator chasing one is not chasing the other.
    #[error("token is not valid yet")]
    NotYetValid,
    /// The `iss` claim is not the configured issuer.
    #[error("token issuer does not match")]
    IssuerMismatch,
    /// The `aud` claim does not contain the configured audience.
    #[error("token audience does not match")]
    AudienceMismatch,
    /// The `exp` claim has passed.
    #[error("token expired")]
    Expired,
    /// The key set could not be fetched or parsed.
    ///
    /// Not evidence about the token. Becomes `UZ-AUTH-004`.
    #[error("signing key set is unavailable")]
    KeySetUnavailable,
    /// This deployment has no identity provider configured.
    ///
    /// A REJECTION, not an outage: [`Self::is_provider_fault`] answers `false`
    /// for it. An operator who never configured an issuer has not suffered an
    /// outage, and telling a caller to retry would be a lie.
    #[error("no identity provider is configured")]
    NotConfigured,
}

impl VerifyError {
    /// Whether this failure describes the PROVIDER rather than the token.
    ///
    /// The one bit the authenticator needs in order to answer `UZ-AUTH-004`
    /// instead of a rejection, and it lives here so a new variant has to
    /// declare which side it falls on.
    #[must_use]
    pub const fn is_provider_fault(self) -> bool {
        matches!(self, Self::KeySetUnavailable)
    }
}

/// Verifies a signed session token against a key set.
///
/// # Errors
/// [`VerifyError`], which the caller redacts before it reaches a client.
///
/// # Design
///
/// One method, per `M-DI-HIERARCHY`. The implementation that fetches a real
/// key set lives in `afd_identity`, so this crate stays free of an HTTP client
/// and its branches stay provable with fixtures.
pub trait TokenVerifier: Send + Sync + std::fmt::Debug {
    /// Verifies the token for `plane` and returns what it claimed.
    ///
    /// The plane is part of the question because a token's audience is: one
    /// issued for the MCP server is good there and refused on every other
    /// plane. There is no default, so a caller cannot forget to say.
    ///
    /// # Errors
    /// [`VerifyError`] describing either the token or the key set.
    fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedClaims, VerifyError>> + Send;
}

/// A shared verifier is still a verifier.
///
/// The composition root holds ONE verifier and hands a handle to each plane's
/// registry, because a verifier owns a key-set cache: cloning it would give each
/// plane a cache of its own, each fetching the provider's key set on its own
/// schedule and each answering from a different generation of it. `Arc` is what
/// makes "cheap to clone" (`M-SERVICES-CLONE`) true for a type whose whole
/// value is that there is one of it.
///
/// Declared here rather than at the composition root so the reason travels with
/// the trait, and so any future seam with the same property has the shape to
/// copy.
impl<V: TokenVerifier> TokenVerifier for std::sync::Arc<V> {
    fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedClaims, VerifyError>> + Send {
        V::verify(self, plane, presented)
    }
}

/// The verifier a deployment with no identity provider holds.
///
/// Not a stub and not a test double — it is what `OIDC_ISSUER` being unset
/// MEANS, expressed as a type. An `Option<Verifier>` would be an optional
/// every reader has to trace to find out what happens when it is `None`. Here
/// the answer is the type's whole body.
///
/// It is also what makes credential routing's second half structural rather than
/// procedural: with no OIDC verifier configured, an `ak_` API key or `agt_r`
/// runner credential is still resolved, because those classes never consult the
/// JWKS verifier at all.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoVerifier;

impl TokenVerifier for NoVerifier {
    fn verify(
        &self,
        _plane: Plane,
        _presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedClaims, VerifyError>> + Send {
        std::future::ready(Err(VerifyError::NotConfigured))
    }
}
