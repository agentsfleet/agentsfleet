//! Published RSA (`RS256`) and Ed25519 (`EdDSA`) signing keys, decoded by jsonwebtoken.

use crate::error::Result;
use crate::jwt::SigningAlg;
use afd_auth::verifier::VerifyError;
use jsonwebtoken::jwk::{
    AlgorithmParameters, EllipticCurve, Jwk, KeyAlgorithm, KeyOperations, PublicKeyUse,
};

/// Byte length of an Ed25519 public key (`RFC 8037`).
pub const ED25519_PUBLIC_KEY_BYTES: usize = 32;

/// Smallest modulus this daemon will verify against, in bytes (2048 bits).
///
/// Equal to `RSA_PKCS1_2048_8192_SHA256`'s own floor: naming it here rather
/// than trusting the constant means a key that would be rejected deep inside
/// ring is rejected at parse, where the reason can be reported.
// limit: AU06
pub const MIN_MODULUS_BYTES: usize = 256;
/// Largest, also matching the verification parameters (8192 bits).
// limit: AU06
pub const MAX_MODULUS_BYTES: usize = 1024;

/// A published signing key with its prepared verification material.
#[derive(Debug, Clone)]
pub struct SigningKey {
    kid: Box<str>,
    alg: SigningAlg,
    pub(crate) decoding_key: jsonwebtoken::DecodingKey,
}

impl SigningKey {
    /// The identifier a token's `kid` header selects this key by.
    #[must_use]
    pub fn kid(&self) -> &str {
        &self.kid
    }

    /// The signature algorithm this key verifies.
    #[must_use]
    pub(crate) const fn alg(&self) -> SigningAlg {
        self.alg
    }

    /// Prepared verification key decoded from the published JWK.
    #[must_use]
    pub const fn decoding_key(&self) -> &jsonwebtoken::DecodingKey {
        &self.decoding_key
    }
}

/// A key set as published, parsed down to what this daemon can use.
#[derive(Debug, Clone, Default)]
pub struct JwkKeySet {
    keys: Vec<SigningKey>,
    rejected: usize,
}

impl JwkKeySet {
    /// The key matching `kid`, or `None` when the set does not carry it.
    ///
    /// A miss is what triggers a refresh — an issuer that rotated keys
    /// publishes the new one before it signs with it, so a `kid` this set does
    /// not know usually means the set is simply old.
    #[must_use]
    pub fn find(&self, kid: &str) -> Option<&SigningKey> {
        self.keys.iter().find(|key| &*key.kid == kid)
    }

    /// How many usable keys the set carries.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the set carries no usable key.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// How many published keys this daemon declined — wrong key type, missing
    /// components, or a modulus outside the verifiable range.
    ///
    /// Reported rather than discarded so boot can say "the issuer published
    /// three keys and this daemon can use none of them", which is a different
    /// operator problem from "the issuer published nothing".
    #[must_use]
    pub const fn rejected(&self) -> usize {
        self.rejected
    }

    /// Whether this set can verify anything at all.
    ///
    /// The check the daemon runs at boot. A set with keys the daemon cannot use is a
    /// configuration failure that must refuse startup, not a per-request 401
    /// that looks like every user's token going bad at once.
    #[must_use]
    pub const fn usable(&self) -> bool {
        !self.is_empty()
    }

    /// Parses a published JWKS document.
    ///
    /// # Errors
    /// [`VerifyError::KeySetUnavailable`] when the document does not parse, or
    /// carries no key this daemon can verify against. Both are the issuer's
    /// problem rather than the caller's, so neither is a rejection.
    ///
    /// Individual unusable keys are SKIPPED rather than fatal: a set may
    /// legitimately publish an EC key beside an RSA one, and refusing the whole
    /// document over a key we were never going to use would be an outage
    /// authored by strictness.
    pub fn parse(raw: &[u8]) -> Result<Self, VerifyError> {
        let doc: Document<'_> = af_core::json::object_from_slice(raw)
            .map_err(|_invalid| VerifyError::KeySetUnavailable)?;
        let mut keys = Vec::with_capacity(doc.keys.len());
        let mut rejected = 0_usize;
        for jwk in doc.keys {
            match signing_key(jwk) {
                Some(key) => {
                    if keys.iter().any(|held: &SigningKey| held.kid == key.kid) {
                        return Err(VerifyError::KeySetUnavailable);
                    }
                    keys.push(key);
                }
                None => rejected = rejected.saturating_add(1),
            }
        }
        if keys.is_empty() {
            return Err(VerifyError::KeySetUnavailable);
        }
        Ok(Self { keys, rejected })
    }
}

/// The published document's shape. Unknown fields are ignored — a key set
/// carries provider-specific extras and refusing them would be brittle.
#[derive(Debug, serde::Deserialize)]
struct Document<'a> {
    #[serde(borrow)]
    keys: Vec<&'a serde_json::value::RawValue>,
}

/// Malformed or incompatible individual keys do not discard usable siblings.
fn signing_key(value: &serde_json::value::RawValue) -> Option<SigningKey> {
    let jwk: Jwk = serde_json::from_str(value.get()).ok()?;
    if !has_sig_use(&jwk) {
        return None;
    }
    let alg = match &jwk.algorithm {
        AlgorithmParameters::RSA(rsa) => rsa_key_alg(&jwk, rsa)?,
        AlgorithmParameters::OctetKeyPair(okp) => ed25519_key_alg(&jwk, okp)?,
        _ => return None,
    };
    let decoding_key = jsonwebtoken::DecodingKey::from_jwk(&jwk).ok()?;
    let kid = jwk.common.key_id.filter(|kid| !kid.is_empty())?;
    Some(SigningKey {
        kid: kid.into(),
        alg,
        decoding_key,
    })
}

fn has_sig_use(jwk: &Jwk) -> bool {
    let use_ok = jwk
        .common
        .public_key_use
        .as_ref()
        .is_none_or(|usage| *usage == PublicKeyUse::Signature);
    let ops_ok = jwk
        .common
        .key_operations
        .as_ref()
        .is_none_or(|ops| ops.contains(&KeyOperations::Verify));
    use_ok && ops_ok
}

fn rsa_key_alg(jwk: &Jwk, rsa: &jsonwebtoken::jwk::RSAKeyParameters) -> Option<SigningAlg> {
    if jwk
        .common
        .key_algorithm
        .is_some_and(|declared| declared != KeyAlgorithm::RS256)
    {
        return None;
    }
    let modulus = decode_component(&rsa.n)?;
    (MIN_MODULUS_BYTES..=MAX_MODULUS_BYTES)
        .contains(&modulus.len())
        .then_some(SigningAlg::Rs256)
}

fn ed25519_key_alg(
    jwk: &Jwk,
    okp: &jsonwebtoken::jwk::OctetKeyPairParameters,
) -> Option<SigningAlg> {
    if okp.curve != EllipticCurve::Ed25519
        || jwk
            .common
            .key_algorithm
            .is_some_and(|declared| declared != KeyAlgorithm::EdDSA)
    {
        return None;
    }
    let public_bytes = decode_component(&okp.x)?;
    (public_bytes.len() == ED25519_PUBLIC_KEY_BYTES).then_some(SigningAlg::EdDsa)
}

/// Decodes the modulus to enforce the daemon's supported RSA size range.
fn decode_component(value: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(value)
        .ok()
}
