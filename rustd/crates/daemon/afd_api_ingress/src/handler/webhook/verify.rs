//! The wall, as every route in this family crosses it.
//!
//! One function, because there is exactly one correct order and a second copy
//! of it is a second chance to get the order wrong: the fleet route and the
//! App ingress would drift on which refusal comes first.
//!
//! # The order, and what each step's absence would cost
//!
//! 1. **Resolve the fleet.** No row, or no webhook trigger ⇒ `UZ-WH-001`. Both
//!    are one answer: distinguishing them confirms a fleet id to a guesser.
//!    The binding already carries the recipe selected by the stored trigger.
//! 2. **Open the secret.** Absent, unparseable, or empty ⇒ `UZ-WH-020`.
//! 3. **Verify.** `af_webhook` decides, in constant time.
//! 4. **Only now** is the body handed back to be parsed.
//!
//! Nothing before step 4 reads the body as anything but bytes to hash.

use std::sync::Arc;

use af_core::error_code;
use af_core::id::Uuid7;
use af_webhook::vendor::svix;
use af_webhook::{Family, Proof, Refusal as WallRefusal, Scheme, Verdict};
use afd_ingress::Binding;
use axum::body::Bytes;
use http::HeaderMap;

use super::text;
use crate::handler::Refusal;
use crate::services::{IngressPlane, WebhookDelivery as _};

/// The scoped event a failed resolution is logged under.
pub(super) const EVENT_BINDING: &str = "webhook_binding_failed";

/// The refusal a delivery to a fleet this daemon does not serve earns.
///
/// The sentence for `UZ-WH-001`. A provider's delivery log shows it to an
/// operator wiring up an integration.
pub(super) const DETAIL_FLEET_NOT_FOUND: &str = "No fleet is registered for this webhook endpoint.";

/// A delivery that proved itself, with the fleet it proved itself to.
///
/// Constructible only by [`verified`], which is the guarantee: a route holding
/// one of these is holding a body the wall has already passed, and a route that
/// wants the body has no other way to get it.
#[derive(Debug)]
pub(crate) struct Verified {
    /// The fleet, its workspace, and the trigger the delivery was measured on.
    pub(crate) binding: Binding,
    /// The RAW bytes, exactly as received.
    ///
    /// Never re-serialized: the tag was computed over these, and a body that
    /// went through a parse and back is a different byte string that would not
    /// verify — which is why this is handed on rather than a parsed tree.
    pub(crate) body: Bytes,
    /// A replay key authenticated by the selected recipe.
    pub(crate) replay_id: String,
}

/// Proves a delivery, or answers the refusal it earned.
///
/// # Errors
/// `UZ-WH-001` for a fleet this daemon does not serve, `UZ-WH-020` for one with
/// no usable secret, `UZ-WH-010` for a signature that did not match and
/// `UZ-WH-011` for one that arrived outside its window. Every internal failure —
/// a datastore that would not answer, a stored document that no longer parses —
/// is rendered from the ingress crate's own error rather than restated here.
pub(crate) async fn verified<D: IngressPlane>(
    services: &Arc<D>,
    fleet: &Uuid7,
    source: &str,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Verified, Refusal> {
    let binding = services
        .ingress()
        .binding(fleet, source)
        .await
        .map_err(Refusal::at(EVENT_BINDING))?
        .ok_or_else(|| {
            Refusal::coded(error_code::WEBHOOK_FLEET_NOT_FOUND, DETAIL_FLEET_NOT_FOUND)
        })?;

    let family = binding.family();

    let Some(secret) = services
        .ingress()
        .signing_secret(&binding)
        .await
        .map_err(Refusal::at(EVENT_BINDING))?
    else {
        return Err(wall(WallRefusal::Unconfigured));
    };

    let proof = proof_for(family, &binding, headers, &body);
    let id = proof.id;
    match family.verify_at(&secret, proof, services.now().as_second()) {
        Verdict::Verified => {
            // Svix signs this identifier. Other recipes authenticate the body.
            let replay_id = if family == Family::SvixV1 {
                bounded_replay_id(id.unwrap_or_default())
            } else {
                afd_ingress::replay_id(&body)
            };
            Ok(Verified {
                binding,
                body,
                replay_id,
            })
        }
        Verdict::Refused(refusal) => Err(wall(refusal)),
    }
}

/// Header names follow the stored recipe, regardless of other offered headers.
fn proof_for<'a>(
    family: Family,
    binding: &'a Binding,
    headers: &'a HeaderMap,
    body: &'a [u8],
) -> Proof<'a> {
    let (signature, timestamp, id) = match family {
        Family::BodyHexSha256
        | Family::BodyHex
        | Family::BodyBase64Sha256
        | Family::SharedToken => (
            binding
                .signature_header()
                .and_then(|name| text(headers, name)),
            None,
            None,
        ),
        Family::SlackV0 => (
            text(headers, Scheme::SlackV0.signature_header()),
            Scheme::SlackV0
                .timestamp_header()
                .and_then(|name| text(headers, name)),
            None,
        ),
        Family::SvixV1 => (
            text(headers, svix::SIGNATURE_HEADER),
            text(headers, svix::TIMESTAMP_HEADER),
            text(headers, svix::ID_HEADER),
        ),
    };
    Proof {
        signature,
        timestamp,
        id,
        body,
    }
}

/// A delivery the platform's own App secret proved.
///
/// Carries no [`Binding`], and that absence is the App ingress in one type: the
/// delivery has proved it came from the App, which says nothing yet about which
/// fleets it is for. Those are resolved AFTER this, from the payload's own
/// installation id. Constructible only by [`super::verify_platform`], for the same reason
/// [`Verified`] is.
#[derive(Debug)]
pub(crate) struct ProvenApp {
    /// The RAW bytes, exactly as received — see [`Verified::body`].
    pub(crate) body: Bytes,
}

/// Caps an external delivery identifier at the 64-byte SHA-256 hex digest
/// width by hashing longer identifiers deterministically so untrusted headers
/// can never overflow Postgres's B-tree index on `producer_key`.
pub(crate) fn bounded_replay_id(raw: &str) -> String {
    // not a limit: SHA-256 hex digest width; longer external IDs are deterministically hashed, never refused
    const SHA256_HEX_LEN: usize = af_crypto::digest::SHA256_LEN * 2;
    if raw.len() > SHA256_HEX_LEN {
        afd_ingress::replay_id(raw.as_bytes())
    } else {
        raw.to_owned()
    }
}

/// The wall's own refusal, rendered.
///
/// The code and the sentence both come from [`WallRefusal`] rather than from
/// this call site, which is what keeps the two ingress families answering one
/// delivery the same way. `af_webhook::verdict` owns the mapping and the
/// `scheme_matrix` suite pins it.
pub(super) fn wall(refusal: WallRefusal) -> Refusal {
    Refusal::coded(refusal.code(), refusal.detail())
}

#[cfg(test)]
mod tests {
    use super::bounded_replay_id;

    #[test]
    fn bounded_replay_id_keeps_short_ids_and_hashes_oversized_ids() {
        let short = "msg_01920000";
        assert_eq!(bounded_replay_id(short), short);

        let exact = "x".repeat(64);
        assert_eq!(bounded_replay_id(&exact), exact);

        let oversized = "x".repeat(65);
        let hashed = bounded_replay_id(&oversized);
        assert_eq!(hashed.len(), 64);
        assert_eq!(hashed, afd_ingress::replay_id(oversized.as_bytes()));
        assert_eq!(bounded_replay_id(&oversized), hashed);
    }
}
