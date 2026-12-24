//! What a verified payload says, and how each claim is read out of it.
//!
//! Split from the verifier for the reason [`crate::jwt`] is: the verifier owns
//! ORDER — signature before claims, and the configuration and clock the policy
//! needs — while this owns SHAPE. Reading a claim out of a JSON object is a
//! pure function over an already-verified payload, so every ladder below is
//! testable without a key, a clock or a network.
//!
//! # Absence is not one thing
//!
//! Two claims here are absent-tolerant and one is not, and the difference is
//! not style. See [`Claims::ceiling`].

use af_core::id::Uuid7;
use afd_auth::verifier::{VerifiedProfile, VerifyError};

/// The tenant claim's name, in both places it may appear.
pub(crate) const CLAIM_TENANT_ID: &str = "tenant_id";
/// The workspace-ceiling claim's name.
const CLAIM_WORKSPACE_ID: &str = "workspace_id";
/// The object the provider nests its metadata claims under.
///
/// `crate::metadata` writes exactly two keys into `public_metadata`, and the
/// session-token template projects `metadata.tenant_id` — so on a real
/// deployment the tenant is NESTED, and a reader that only looked at the top
/// level would find it on no production token at all.
const CLAIM_METADATA: &str = "metadata";

/// The standard OAuth 2.0 claim an access token names its scopes in.
const CLAIM_GRANTED_SCOPES: &str = "scope";

/// The claims this daemon reads. Everything else the issuer sends is ignored.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct Claims {
    pub(crate) sub: Option<String>,
    pub(crate) iss: Option<String>,
    pub(crate) aud: Option<serde_json::Value>,
    /// Authorized party (OIDC Core §3.1.3.7), required when `aud` has multiple entries.
    pub(crate) azp: Option<String>,
    /// The client an access token was issued to (RFC 9068 §2.2).
    pub(crate) client_id: Option<String>,
    pub(crate) exp: Option<i64>,
    /// The "not before" instant, checked when the issuer sends one.
    ///
    /// Named rather than left in `rest` so a token carrying two of them is a
    /// duplicate-field refusal rather than a silent last-one-wins.
    ///
    /// Deliberately WIDER than `exp`'s `i64`. A `NumericDate` is "a JSON numeric
    /// value", which RFC 7519 says may be non-integer, and this claim was
    /// previously carried in `rest` where any shape was tolerated — so naming
    /// it as an integer would turn a conforming `"nbf": 1704067400.5` into a
    /// whole-verification `Malformed`, an authentication outage for that issuer
    /// reported as a bad token. `exp` carries the narrower type already and is
    /// left alone: widening it is a behaviour change to a claim this milestone
    /// was not asked to touch.
    pub(crate) nbf: Option<f64>,
    /// Everything else, so the nested metadata object stays reachable without
    /// naming a second struct for one lookup.
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
    /// The capability claim, top level ONLY.
    ///
    /// A ladder that tried `OAuth2`'s `scope` BEFORE this one would let a token
    /// carrying a standard `scope` claim silently supply a different capability
    /// set. One place, and a reader that cannot say which value it trusted is
    /// the bug.
    pub(crate) scopes: Option<String>,
}

impl Claims {
    /// The raw string of `name`, read top-level first and then under `metadata`.
    ///
    /// A top-level projection wins over the nested one, so a template that
    /// starts projecting to the top level does not need both readers changed at
    /// once. One function rather than one per claim, so the two readers below
    /// cannot drift in WHERE they look.
    fn raw_claim(&self, name: &str) -> Option<&str> {
        self.rest
            .get(name)
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                self.rest
                    .get(CLAIM_METADATA)?
                    .as_object()?
                    .get(name)?
                    .as_str()
            })
    }

    /// Wherever `name` carries a VALUE, top level before `metadata`, whatever
    /// type.
    ///
    /// The distinction [`Self::raw_claim`] cannot make. That one asks "is there
    /// a readable string here", so a value of the wrong type reads to it as no
    /// value at all — which is the right answer for a claim that grants and the
    /// wrong one for a claim that restricts. A number, an object or a boolean
    /// under `workspace_id` is still something an operator put there.
    ///
    /// A `null` does not stop the ladder, and that is the one rung where both
    /// readers must agree. `null` is the spelling of "no value", so a rung
    /// carrying one is an EMPTY rung rather than an answer: selecting it would
    /// let a template that projects `workspace_id: null` at the top level hide
    /// a ceiling sitting under `metadata`, and hide it as "no ceiling" — the
    /// same silent grant [`Self::ceiling`] exists to refuse, reached by the one
    /// route that walks past its type check. [`Self::raw_claim`] already skips
    /// a null because `as_str()` reads it as absent; this skips it on purpose
    /// rather than as a side effect of asking a different question.
    fn present_claim(&self, name: &str) -> Option<&serde_json::Value> {
        self.rest
            .get(name)
            .filter(|value| !value.is_null())
            .or_else(|| self.rest.get(CLAIM_METADATA)?.as_object()?.get(name))
    }

    /// An IDENTIFYING claim, where an unreadable value reads as absent.
    ///
    /// Deliberate, and only safe because of what absence costs here: the daemon
    /// refuses a principal with no tenant anyway, so both roads end in a
    /// refusal, and failing the whole verification would report a provisioning
    /// problem as a bad token.
    pub(crate) fn identifier(&self, name: &str) -> Option<Uuid7> {
        let raw = self.raw_claim(name)?;
        Uuid7::parse(raw).ok()
    }

    /// The scopes an access token was granted, from the standard `scope` claim.
    ///
    /// Top level only, and read for an MCP grant alone. A browser session names
    /// its scopes in `scopes`, and a reader that tried both would not know
    /// which of the two it trusted. A value that is not a string reads as
    /// absent, which grants nothing.
    pub(crate) fn granted_scopes(&self) -> Option<&str> {
        self.rest.get(CLAIM_GRANTED_SCOPES)?.as_str()
    }

    /// The workspace ceiling — absent when unset, an ERROR when unreadable.
    ///
    /// # Why this one is fallible when [`Self::identifier`] is not
    ///
    /// For an identifying claim, absent and unreadable mean the same thing and
    /// both end in a refusal. For a NARROWING one they are opposites. An absent
    /// ceiling means no ceiling — the permissive default every token in service
    /// relies on — while an unreadable one is a restriction an operator applied
    /// and this daemon cannot honour. Reading the second as the first grants
    /// exactly the access the ceiling existed to withhold, and reports nothing,
    /// because from the authoriser's side it is indistinguishable from a person
    /// who was never confined at all.
    ///
    /// The identifier is strict — canonical lowercase, version 7, RFC 4122
    /// variant — so this is not a theoretical arm: a v4 identifier, an
    /// uppercase one, or a prefixed one all land here.
    ///
    /// Presence is decided on the VALUE, not on whether it reads as a string.
    /// A `workspace_id` of `42`, `true` or `{}` is a restriction someone set and
    /// this daemon cannot apply, so it refuses — reading it as "no ceiling"
    /// would be the same silent grant by a different route, and asking only
    /// `as_str()` is exactly how it would come back.
    ///
    /// An explicit JSON `null` is the exception, and is treated as absent: it
    /// is the spelling of "no value", not of a restriction, so a template that
    /// projects an unset field as `null` must not refuse every token it mints.
    /// [`Self::present_claim`] skips it rather than selecting it, so "absent"
    /// means absent from the whole ladder — a null at the top level leaves a
    /// ceiling under `metadata` still readable, and still enforced.
    ///
    /// # Errors
    /// [`VerifyError::UnreadableCeiling`] when the claim is present with any
    /// value other than `null` that is not a canonical identifier.
    pub(crate) fn ceiling(&self) -> Result<Option<Uuid7>, VerifyError> {
        let Some(value) = self.present_claim(CLAIM_WORKSPACE_ID) else {
            return Ok(None);
        };
        if value.is_null() {
            return Ok(None);
        }
        value
            .as_str()
            .and_then(|raw| Uuid7::parse(raw).ok())
            .map(Some)
            .ok_or(VerifyError::UnreadableCeiling)
    }

    /// Whether `aud` names `wanted`, as a string or inside an array.
    ///
    /// Both shapes are legal in the specification and providers use both, so
    /// accepting only one would refuse a conforming token.
    pub(crate) fn audience_contains(&self, wanted: &str) -> bool {
        match &self.aud {
            Some(serde_json::Value::String(one)) => one == wanted,
            Some(serde_json::Value::Array(many)) => many
                .iter()
                .any(|item| item.as_str().is_some_and(|value| value == wanted)),
            _ => false,
        }
    }

    /// Whether `aud` is an array carrying more than one audience value.
    pub(crate) fn has_multiple_audiences(&self) -> bool {
        matches!(&self.aud, Some(serde_json::Value::Array(many)) if many.len() > 1)
    }

    /// Standard OIDC profile claims when `email_verified` is explicitly `true`.
    ///
    /// Self-hosted JIT account bootstrap requires a provider-verified address;
    /// an unverified or missing `email_verified` claim returns `None` so callers
    /// fail closed or consult `/userinfo`.
    pub(crate) fn verified_profile(&self) -> Option<VerifiedProfile> {
        let verified = self
            .rest
            .get("email_verified")
            .and_then(serde_json::Value::as_bool)?;
        if !verified {
            return None;
        }
        let email = self
            .rest
            .get("email")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|raw| !raw.is_empty() && raw.contains('@'))?;
        let non_empty = |key: &str| {
            self.rest
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|raw| !raw.is_empty())
        };
        let display_name = non_empty("name")
            .or_else(|| non_empty("preferred_username"))
            .map(Into::into);
        Some(VerifiedProfile {
            email: email.into(),
            display_name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Claims;

    #[test]
    fn null_metadata_workspace_ceiling_reads_as_absent() -> Result<(), Box<dyn std::error::Error>> {
        let claims: Claims = serde_json::from_value(serde_json::json!({
            "sub": "user_1",
            "exp": 9_999_999_999_u64,
            "metadata": { "workspace_id": null }
        }))?;
        assert_eq!(claims.ceiling(), Ok(None));
        assert_eq!(claims.identifier("missing"), None);
        Ok(())
    }
}
