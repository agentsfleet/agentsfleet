//! Standard `OpenID` Connect profile claim names and verified-profile extraction.
//!
//! Shared by JWT claim parsing (`jwks::claims`) and `/userinfo` responses
//! (`discovery`) so both paths enforce identical email-verification and
//! display-name fallback rules.

use afd_auth::verifier::VerifiedProfile;
use serde_json::{Map, Value};

/// Standard `OpenID` Connect subject claim (`sub`).
pub const CLAIM_SUBJECT: &str = "sub";

/// Standard `OpenID` Connect email claim (`email`).
pub const CLAIM_EMAIL: &str = "email";

/// Standard `OpenID` Connect email-verification flag (`email_verified`).
pub const CLAIM_EMAIL_VERIFIED: &str = "email_verified";

/// Standard `OpenID` Connect full-name claim (`name`).
pub const CLAIM_NAME: &str = "name";

/// Standard `OpenID` Connect preferred-username fallback claim (`preferred_username`).
pub const CLAIM_PREFERRED_USERNAME: &str = "preferred_username";

/// Extracts a [`VerifiedProfile`] from an `OpenID` Connect JSON claim object.
///
/// Returns `None` unless `email_verified` is explicitly `true` and `email` is a
/// non-empty address. Falls back from `name` to `preferred_username` when
/// `name` is absent, null, or blank.
#[must_use]
pub fn verified_profile_from_claims(claims: &Map<String, Value>) -> Option<VerifiedProfile> {
    if claims.get(CLAIM_EMAIL_VERIFIED).and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let email = non_empty_claim(claims, CLAIM_EMAIL).filter(|raw| raw.contains('@'))?;
    let display_name = non_empty_claim(claims, CLAIM_NAME)
        .or_else(|| non_empty_claim(claims, CLAIM_PREFERRED_USERNAME))
        .map(Into::into);
    Some(VerifiedProfile {
        email: email.into(),
        display_name,
    })
}

/// Returns a trimmed, non-empty string claim from `claims`.
#[must_use]
pub fn non_empty_claim<'a>(claims: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    claims
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
}
