//! Taking a session token apart, before any key is involved.
//!
//! Split from the verifier because the two fail for different reasons and are
//! testable at different costs: everything here is a pure function over bytes,
//! so the malformed-token branches need no key set, no clock and no network.
//!
//! # What is deliberately NOT here
//!
//! Nothing decides whether a token is ACCEPTABLE. This module answers "what
//! does it say", and every claim check — issuer, audience, expiry — lives in
//! the verifier where the configuration and the clock are. Splitting it the
//! other way would put policy in a parser.

use crate::error::Result;
use afd_auth::verifier::VerifyError;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The three base64url segments of a compact JWS, still encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Segments<'a> {
    /// The encoded header, kept encoded because it is half the signing input.
    pub(crate) header: &'a str,
    /// The encoded payload, for the same reason.
    pub(crate) payload: &'a str,
    /// The encoded signature.
    pub(crate) signature: &'a str,
}

impl<'a> Segments<'a> {
    /// Splits `token` on its two dots.
    ///
    /// # Errors
    /// [`VerifyError::Malformed`] unless there are exactly three non-empty
    /// segments. Exactly three: a four-segment value is JWE, which this daemon
    /// does not accept, and accepting it here would hand an encrypted token to
    /// a signature verifier that would then read its ciphertext as a payload.
    pub(crate) fn split(token: &'a str) -> Result<Self, VerifyError> {
        let mut parts = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(VerifyError::Malformed);
        };
        if header.is_empty() || payload.is_empty() || signature.is_empty() {
            return Err(VerifyError::Malformed);
        }
        Ok(Self {
            header,
            payload,
            signature,
        })
    }
}

/// Decodes one base64url segment, without padding.
///
/// # Errors
/// [`VerifyError::Malformed`]. A segment that does not decode is a malformed
/// token and nothing else — never a signature failure, which would suggest to
/// an operator that a key had rotated.
pub(crate) fn decode_segment(segment: &str) -> Result<Vec<u8>, VerifyError> {
    URL_SAFE_NO_PAD
        .decode(segment)
        .map_err(|_invalid| VerifyError::Malformed)
}

/// The two signing algorithms this daemon accepts.
///
/// An explicit two-entry allowlist (`RS256` for Clerk and RSA OIDC providers,
/// `EdDSA` for `Ed25519` providers such as Rauthy) rather than a blocklist of
/// dangerous ones: `none` and symmetric `HS*` algorithms stay unreachable by
/// construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SigningAlg {
    /// RSASSA-PKCS1-v1_5 using SHA-256 (`RS256`).
    Rs256,
    /// Edwards-curve Digital Signature Algorithm over `Ed25519` (`EdDSA`).
    EdDsa,
}

impl SigningAlg {
    /// Parses a JWS `alg` header string into the allowed algorithm enum.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "RS256" => Some(Self::Rs256),
            "EdDSA" => Some(Self::EdDsa),
            _ => None,
        }
    }

    /// Maps into `jsonwebtoken`'s signature algorithm enum.
    pub(crate) const fn to_jsonwebtoken(self) -> jsonwebtoken::Algorithm {
        match self {
            Self::Rs256 => jsonwebtoken::Algorithm::RS256,
            Self::EdDsa => jsonwebtoken::Algorithm::EdDSA,
        }
    }
}

/// The parsed, validated JWS header fields this verifier acts on.
pub(crate) struct Header {
    /// The accepted signing algorithm.
    signing_alg: SigningAlg,
    /// What kind of token this is, when the issuer says.
    typ: Option<String>,
}

/// Raw JSON header decoded before allowlist validation.
#[derive(Debug, serde::Deserialize)]
struct RawHeader {
    alg: String,
    kid: Option<String>,
    typ: Option<String>,
}

/// The type RFC 9068 gives an OAuth 2.0 access token, less the `application/`
/// an issuer may write before it.
const ACCESS_TOKEN: &str = "at+jwt";

impl Header {
    /// Parses and validates a decoded header.
    ///
    /// # Errors
    /// - [`VerifyError::Malformed`] when it is not a JSON object with an `alg`.
    /// - [`VerifyError::UnsupportedAlgorithm`] when `alg` is neither `RS256` nor `EdDSA`.
    /// - [`VerifyError::MissingKeyId`] when there is no `kid` to select a key.
    pub(crate) fn parse(raw: &[u8]) -> Result<(Self, String), VerifyError> {
        let parsed: RawHeader =
            af_core::json::object_from_slice(raw).map_err(|_invalid| VerifyError::Malformed)?;
        let signing_alg =
            SigningAlg::parse(&parsed.alg).ok_or(VerifyError::UnsupportedAlgorithm)?;
        let kid = parsed.kid.ok_or(VerifyError::MissingKeyId)?;
        Ok((
            Self {
                signing_alg,
                typ: parsed.typ,
            },
            kid,
        ))
    }

    /// The validated signing algorithm from the token header.
    pub(crate) const fn signing_alg(&self) -> SigningAlg {
        self.signing_alg
    }

    /// Whether the token says it is an access token, which a person granted an
    /// app, rather than proof of a sign-in.
    pub(crate) fn is_access_token(&self) -> bool {
        let named = self.typ.as_deref().map(str::to_ascii_lowercase);
        named.is_some_and(|typ| typ.strip_prefix("application/").unwrap_or(&typ) == ACCESS_TOKEN)
    }
}
