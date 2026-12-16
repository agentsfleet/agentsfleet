//! Asymmetric JSON Web Key Set (`JWKS`) webhook JWT verification.
//!
//! Backed entirely by `jsonwebtoken` (AWS-LC) — zero hand-rolled signature or
//! key parsing. Any vendor that signs webhook deliveries with an asymmetric JWT
//! (Zoho Desk, Google Pub/Sub, Apple, Auth0, Atlassian Forge) plugs in by
//! supplying a [`JwksSource`] and a declarative [`JwtPolicy`].

use std::collections::HashMap;
use std::fmt;

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;

use crate::freshness::MAX_DRIFT_SECONDS;
use crate::verdict::{Refusal, Verdict};

/// Resolves a verified public [`DecodingKey`] for a JWT header `kid`.
///
/// Protocol-layer seam with zero HTTP/runtime coupling: daemon callers plug in
/// cached HTTP JWKS sources while unit tests plug in [`StaticJwks`].
pub trait JwksSource: Send + Sync + fmt::Debug {
    /// Returns the public key for `kid`, or `None` when absent from the key set.
    fn decoding_key(&self, kid: &str) -> Option<DecodingKey>;
}

/// Static JWKS document parsed once through `jsonwebtoken::jwk::JwkSet`.
pub struct StaticJwks {
    keys: HashMap<String, DecodingKey>,
}

impl fmt::Debug for StaticJwks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaticJwks")
            .field("key_count", &self.keys.len())
            .finish()
    }
}

impl StaticJwks {
    /// Parses a standard RFC 7517 JWKS JSON document into verifiable keys indexed by `kid`.
    ///
    /// Unusable or keyless individual entries are skipped rather than failing the
    /// whole set; returns `None` if the JSON is invalid or holds zero usable keys.
    #[must_use]
    pub fn from_json(raw: &[u8]) -> Option<Self> {
        let jwk_set: JwkSet = serde_json::from_slice(raw).ok()?;
        let mut keys = HashMap::new();
        for jwk in &jwk_set.keys {
            let Some(kid) = jwk.common.key_id.as_deref().filter(|id| !id.is_empty()) else {
                continue;
            };
            if let Ok(key) = DecodingKey::from_jwk(jwk) {
                keys.insert(kid.to_owned(), key);
            }
        }
        (!keys.is_empty()).then_some(Self { keys })
    }
}

impl JwksSource for StaticJwks {
    fn decoding_key(&self, kid: &str) -> Option<DecodingKey> {
        self.keys.get(kid).cloned()
    }
}

/// Declarative validation rules for an asymmetric webhook JWT.
#[derive(Debug, Clone, Copy)]
pub struct JwtPolicy<'a> {
    /// Allowed asymmetric signing algorithms (never accepts `HS*` or `none`).
    pub algorithms: &'a [Algorithm],
    /// Expected `iss` claim, when required by the vendor.
    pub issuer: Option<&'a str>,
    /// Expected `aud` claim, when required by the vendor.
    pub audience: Option<&'a str>,
    /// Maximum allowed clock drift in seconds (defaults to [`MAX_DRIFT_SECONDS`]).
    pub leeway_seconds: i64,
}

impl<'a> JwtPolicy<'a> {
    /// Standard RS256 policy with [`MAX_DRIFT_SECONDS`] clock-drift tolerance.
    #[must_use]
    pub const fn rs256(issuer: Option<&'a str>, audience: Option<&'a str>) -> Self {
        Self {
            algorithms: &[Algorithm::RS256],
            issuer,
            audience,
            leeway_seconds: MAX_DRIFT_SECONDS,
        }
    }
}

#[derive(Deserialize)]
struct TimeClaims {
    exp: Option<i64>,
    nbf: Option<i64>,
}

/// Verifies `token` against `source` and `policy` at injected Unix instant `now`.
///
/// Checks algorithm allowlist and signature BEFORE trusting any claim, then
/// enforces `exp` and `nbf` strictly against `now` with `policy.leeway_seconds`.
pub fn verify_jwt(
    source: &dyn JwksSource,
    policy: &JwtPolicy<'_>,
    token: Option<&str>,
    now: i64,
) -> Verdict {
    let Some(raw) = token.filter(|t| !t.is_empty()) else {
        return Verdict::Refused(Refusal::Signature);
    };
    let Ok(header) = jsonwebtoken::decode_header(raw) else {
        return Verdict::Refused(Refusal::Signature);
    };
    if !policy.algorithms.contains(&header.alg) {
        return Verdict::Refused(Refusal::Signature);
    }
    let Some(kid) = header.kid.as_deref().filter(|id| !id.is_empty()) else {
        return Verdict::Refused(Refusal::Signature);
    };
    let Some(key) = source.decoding_key(kid) else {
        return Verdict::Refused(Refusal::Signature);
    };
    let mut validation = Validation::new(header.alg);
    validation.required_spec_claims.clear();
    validation.validate_exp = false;
    validation.validate_nbf = false;
    if let Some(iss) = policy.issuer {
        validation.set_issuer(&[iss]);
    }
    if let Some(aud) = policy.audience {
        validation.set_audience(&[aud]);
    } else {
        validation.validate_aud = false;
    }
    let Ok(decoded) = jsonwebtoken::decode::<TimeClaims>(raw, &key, &validation) else {
        return Verdict::Refused(Refusal::Signature);
    };
    let leeway = policy.leeway_seconds.max(0);
    if let Some(exp) = decoded.claims.exp
        && now.saturating_sub(leeway) >= exp
    {
        return Verdict::Refused(Refusal::StaleTimestamp);
    }
    if let Some(nbf) = decoded.claims.nbf
        && now.saturating_add(leeway) < nbf
    {
        return Verdict::Refused(Refusal::StaleTimestamp);
    }
    Verdict::Verified
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test signs RSA JWT fixtures")]
    use super::{JwksSource as _, JwtPolicy, StaticJwks, verify_jwt};
    use crate::{Refusal, Verdict};
    use af_crypto::signature::testing::Rs256Signer;
    use base64::Engine as _;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    use jsonwebtoken::{Algorithm, EncodingKey, Header};
    use serde_json::json;

    // Throwaway offline-generated 2048-bit RSA PKCS#1 DER test key (same pattern as afd_identity).
    const TEST_KEY_PKCS1_B64: &str = "MIIEowIBAAKCAQEAxBs4iJWrDhpuy4GQyfrQhtnrXhzEM86cswmwrs9ouW5S4cCi+yzb+xsMZrK2n1AkVkep6c56My6P/13awSMYdtejrSs/b71W+iE83XSWPJJI4sjzUJ0UEU/AQMiMW6LVmWU55n25NyhVOrLxqO3DI5Kb6qlCxDL1yXgyKEmls1e0qXQD2kigsJp6QhcxXgPhAX6wUL0nhSUACPFG468iRU3DLR66dAsTcy7FjNWxh8ljC8ScM9Rm6yNo9i9CGTQQIRwAolMpIMcSxpBKEIhZpwkiEgtwkSvI1s+u5GxSZ6IyBM9tooyb1TlRsWhYm9pkrroGeG0Y3YSdZawXOWrEUwIDAQABAoIBAFC5J8dJXJU8mjjZB6GsxeOMlo8x5i2xMd2c8oayx9f0qtdUtYIREChIFQ29KOFhWuPNMgsVPEYPN6UVnDN+X9ajozNoJv+2/7OMtQIvuJwMV0ZLE6UuU5Fgs7G3G9eoqqYu/et7+x7SUmsMN9+ip33gHqA0tlAO7g/Vk0f0MOomSYGg85ClU9tUVqWS9WOZk7dDcF0zmXDG2aoZEE0oSV62ysQqtkX6ClC2XX4ZtiaBrPGEMB5yxNr6uPiHj7p0IAJtpxRa7jJ5ylWMYqqYGVsGBRkxYsFIDfXs79oxrs9Jf93wZ7A/yyhgWgU9B05LiO8jZ29VlMyu2BqgvP6ITzECgYEA+0UWu8O9vKEMOq2w8AZh9rDQL/L/mJNVFwKok6j6uBQgdvgN5M/ga8tfXj+PR8slFBhydDj80lESxNWwgTzcn7bNglSxdV4A+gCa01o5W6XE0mSe/hug+7pIR2wO9UYNT0gh10Av0xyUn62dLq2qBT60D0HzX57x5Axv6+Ua3TkCgYEAx8xKLWD18oavkQKucVXR/vTb8OWX6qrKG6IFEtzxOAyaRXN7y/cB7rJdl91ytTvZ4djc3lz+Zj9n3DU3HTtj85MktyomawKNpSif4BMx1MzS7cMX24y8ixBzHhroCObu4h200AIWEs3/4HhafTBVLj8tY65WiPfvqrYQPuKAOesCgYEAh3K2zoC1xvkJnpgCyWCnblPh5fcX0Seatsy4EuEERjaTSY5t7uogD/uRbTzV/92CH1MOX5hYsQcDFxgaDZDBXVctcRQ2lQ4XeKzayRPZ142Ei+Wxz0kVfpzsWZPmfFFG23YGyAHRxfuiInF0SbVT8X/bkF38047a1hPeQUs/MAECgYBQLQebPCyWHTw4ycWsz06MrD/SZJ/Y2J5wBk1Y63aVEmGZ+ySzjbSlz8fFGGVemtztR3Qie1jPOSR5dpVeUqXiaaqzIeP2zzh+DVZSugEmLud55+8b+Fb0yy4W558za1BzRo53Zk7rTuUec82ELTARdeLF/IDXR/9SFutgAM6J7wKBgF/WfKsWeV++aRYXS7vsJqq9xM+P1y9JNcIUtItVA7eYe9vbm8/mQ5e1Qln45k1EgzzkcYBBVbuTF5d92xMAHLfdZUjRCDMc752b9B6i1pgPUnd8w1YDoYK7V/wVavOhXuNPc+btdItLFps0+eOa2NCmJ7G4ekqIAvrTRwmwKlJa";

    fn rsa_fixture(kid: &str) -> (StaticJwks, Rs256Signer) {
        let der = STANDARD
            .decode(TEST_KEY_PKCS1_B64)
            .expect("base64 test key");
        let signer = Rs256Signer::from_pkcs1_der(&der);
        let (n, e) = signer.public_components();
        let jwks_json = serde_json::to_vec(&json!({
            "keys": [
                { "kty": "RSA", "use": "sig", "alg": "RS256", "n": URL_SAFE_NO_PAD.encode(&n), "e": URL_SAFE_NO_PAD.encode(&e) },
                { "kty": "RSA", "kid": "bad-rsa", "use": "sig", "alg": "RS256", "n": "!!!", "e": "AQAB" },
                { "kty": "RSA", "kid": kid, "use": "sig", "alg": "RS256", "n": URL_SAFE_NO_PAD.encode(&n), "e": URL_SAFE_NO_PAD.encode(&e) }
            ]
        }))
        .expect("serialize jwks");
        let source = StaticJwks::from_json(&jwks_json).expect("valid static jwks");
        (source, signer)
    }

    fn sign(kid: Option<&str>, signer: &Rs256Signer, claims: &serde_json::Value) -> String {
        let header = kid.map_or_else(
            || json!({ "alg": "RS256", "typ": "JWT" }),
            |k| json!({ "alg": "RS256", "typ": "JWT", "kid": k }),
        );
        let input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string().as_bytes()),
            URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes()),
        );
        let sig = signer.sign(input.as_bytes());
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig))
    }

    #[test]
    fn static_jwks_rejects_invalid_or_empty_documents() {
        assert!(StaticJwks::from_json(b"not-json").is_none());
        assert!(StaticJwks::from_json(br#"{"keys":[]}"#).is_none());
        let (source, _) = rsa_fixture("k1");
        assert!(format!("{source:?}").contains("key_count: 1"));
        assert!(source.decoding_key("k1").is_some());
        assert!(source.decoding_key("missing").is_none());
    }

    #[test]
    fn verify_jwt_enforces_signature_kid_algorithm_claims_and_window() {
        let (source, encoding) = rsa_fixture("vendor-k1");
        let now = 1_800_000_000_i64;
        let policy = JwtPolicy::rs256(Some("https://vendor.example"), Some("agentsfleet"));

        let valid = sign(
            Some("vendor-k1"),
            &encoding,
            &json!({ "iss": "https://vendor.example", "aud": "agentsfleet", "exp": now + 60, "nbf": now - 10 }),
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some(&valid), now),
            Verdict::Verified
        );

        // No-audience policy also verifies cleanly.
        let open_aud = JwtPolicy::rs256(Some("https://vendor.example"), None);
        assert_eq!(
            verify_jwt(&source, &open_aud, Some(&valid), now),
            Verdict::Verified
        );

        // Missing/empty/malformed token, missing kid, unknown kid, wrong alg -> Signature refusal.
        assert_eq!(
            verify_jwt(&source, &policy, None, now),
            Verdict::Refused(Refusal::Signature)
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some("bad"), now),
            Verdict::Refused(Refusal::Signature)
        );
        let no_kid = sign(
            None,
            &encoding,
            &json!({ "iss": "https://vendor.example", "aud": "agentsfleet" }),
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some(&no_kid), now),
            Verdict::Refused(Refusal::Signature)
        );
        let unknown_kid = sign(
            Some("other"),
            &encoding,
            &json!({ "iss": "https://vendor.example", "aud": "agentsfleet" }),
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some(&unknown_kid), now),
            Verdict::Refused(Refusal::Signature)
        );
        let hs_key = EncodingKey::from_secret(b"secret").expect("hs256 key");
        let hs_token = jsonwebtoken::encode(
            &Header::new(Algorithm::HS256),
            &json!({ "iss": "https://vendor.example" }),
            &hs_key,
        )
        .expect("hs256");
        assert_eq!(
            verify_jwt(&source, &policy, Some(&hs_token), now),
            Verdict::Refused(Refusal::Signature)
        );

        // Wrong issuer -> Signature refusal.
        let wrong_iss = sign(
            Some("vendor-k1"),
            &encoding,
            &json!({ "iss": "https://evil.example", "aud": "agentsfleet" }),
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some(&wrong_iss), now),
            Verdict::Refused(Refusal::Signature)
        );

        // Expired past leeway or future nbf past leeway -> Stale refusal.
        let expired = sign(
            Some("vendor-k1"),
            &encoding,
            &json!({ "iss": "https://vendor.example", "aud": "agentsfleet", "exp": now - 600 }),
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some(&expired), now),
            Verdict::Refused(Refusal::StaleTimestamp)
        );
        let future = sign(
            Some("vendor-k1"),
            &encoding,
            &json!({ "iss": "https://vendor.example", "aud": "agentsfleet", "nbf": now + 600 }),
        );
        assert_eq!(
            verify_jwt(&source, &policy, Some(&future), now),
            Verdict::Refused(Refusal::StaleTimestamp)
        );
    }
}
