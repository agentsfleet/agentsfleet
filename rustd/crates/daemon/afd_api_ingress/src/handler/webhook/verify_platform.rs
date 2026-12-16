//! The crossings whose secret belongs to the DEPLOYMENT rather than a fleet.
//!
//! # Why these are together and apart from [`super::verify`]
//!
//! That file's crossing resolves a fleet first and reads a secret through the
//! binding it found. These two cannot: an App signs every installation's
//! deliveries with one secret that belongs to this deployment, and an approval
//! callback is answered before anything has looked up which fleet's gate it
//! resolves. Both therefore read the platform admin workspace, and neither
//! produces a [`super::verify::Verified`] — there is no binding to put in one.
//!
//! # A deployment with no admin workspace refuses every one of these
//!
//! Fail-closed, and not a degradation: without the secret there is nothing to
//! check a signature against, and accepting unverified deliveries on a public
//! endpoint would be strictly worse than serving none.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use af_webhook::Scheme;
use af_webhook::{Refusal as WallRefusal, Verdict};
use afd_connector::{Provider, WebhookLifecycle};
use axum::body::Bytes;
use http::HeaderMap;

use super::text;
use super::verify::{ProvenApp, wall};
use crate::handler::Refusal;
use crate::services::{IngressPlane, WebhookDelivery as _, WorkspaceConnectors as _};

/// The scoped event a failed platform-secret read is logged under.
const EVENT_PLATFORM: &str = "webhook_platform_secret_failed";

/// The header an approval callback carries its proof in.
///
/// The sender is a Slack app an operator configured against the running
/// daemon, so the name is fixed on the wire: renaming it would refuse every
/// callback until the operator reconfigured the app.
pub const HEADER_APPROVAL_SIGNATURE: &str = "x-signature";

/// The header an approval callback carries its signed instant in.
pub const HEADER_APPROVAL_TIMESTAMP: &str = "x-signature-timestamp";

/// The vault key the approval signing secret is stored under.
pub(crate) const APPROVAL_IDENTITY: &str = "approval-signing";

/// Proves a delivery against a secret this DEPLOYMENT holds.
///
/// The five steps [`super::verify::verified`] takes, minus the fleet lookup:
/// resolve the admin workspace, open its secret, verify, and only then hand the
/// body back. The scheme and its two header names are parameters rather than
/// resolved from a source, because the two callers differ in exactly that — an
/// App delivery is read under the provider's own headers, and an approval
/// callback under [`HEADER_APPROVAL_SIGNATURE`] and
/// [`HEADER_APPROVAL_TIMESTAMP`].
///
/// # Errors
/// `UZ-WH-020` for a deployment with no usable secret, `UZ-WH-010` for a
/// signature that did not match and `UZ-WH-011` for one outside its window.
async fn proven<D: IngressPlane>(
    services: &Arc<D>,
    scheme: Scheme,
    secret_key: &str,
    signature_header: &str,
    timestamp_header: Option<&str>,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<ProvenApp, Refusal> {
    let Some(admin) = services.platform_admin_workspace() else {
        return Err(wall(WallRefusal::Unconfigured));
    };

    let Some(secret) = services
        .ingress()
        .platform_secret(admin, secret_key)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
    else {
        return Err(wall(WallRefusal::Unconfigured));
    };

    checked(
        services,
        scheme,
        &secret,
        signature_header,
        timestamp_header,
        headers,
        body,
    )
}

/// The verdict half, once the secret is in hand.
///
/// Split from [`proven`] because the two callers below differ only in WHERE the
/// secret comes from — the ingress seam's platform bag for an App, the
/// connector seam's `<provider>-app` bag for Slack — and nothing else. Keeping
/// the header read and the verdict mapping in one place is what stops the two
/// from drifting into answering the same forged signature differently.
fn checked<D: IngressPlane>(
    services: &Arc<D>,
    scheme: Scheme,
    secret: &SecretBytes,
    signature_header: &str,
    timestamp_header: Option<&str>,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<ProvenApp, Refusal> {
    let presented = text(headers, signature_header);
    let timestamp = timestamp_header.and_then(|name| text(headers, name));

    match scheme.verify_at(
        secret,
        presented,
        timestamp,
        &body,
        services.now().as_second(),
    ) {
        Verdict::Verified => Ok(ProvenApp { body }),
        Verdict::Refused(refusal) => Err(wall(refusal)),
    }
}

/// Proves a connector's inbound delivery against this deployment's app secret.
///
/// Provider-general: the route resolves `scheme` with [`Scheme::for_source`]
/// over the provider's own id, alongside the registry's ingress entry, and the
/// secret comes from the connector seam by provider. Nothing here is
/// per-vendor, so a connector that starts delivering events is a
/// [`af_webhook::Scheme`] arm and a registry arm, not a second copy of this.
///
/// # Why the secret comes from the connector seam and not the ingress one
///
/// A connector's signing secret is a FIELD of its `<provider>-app` vault bag —
/// the same document the OAuth client id and secret live in, because one
/// registration at the vendor produces all of them. [`proven`]'s reader looks
/// for `webhook_secret` in a bag of its own, which that document does not
/// carry, so pointing it here would fail closed on a correctly configured
/// deployment. `afd_connector::app` is the one reader of that bag on either
/// daemon, which is what stops an operator being able to rotate half an app.
///
/// The headers are the scheme's OWN, unlike [`verified_approval`] which reuses
/// the construction under headers this daemon publishes. Here the sender really
/// is the vendor, so the header names are theirs.
///
/// # Errors
/// `UZ-WH-020` for a deployment with no admin workspace, no app for this
/// connector, or an app carrying no signing secret; `UZ-WH-010` for a
/// signature that did not match and `UZ-WH-011` for one outside its window.
pub(crate) async fn verified_connector_events<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    scheme: Scheme,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<ProvenApp, Refusal> {
    let Some(admin) = services.platform_admin_workspace() else {
        return Err(wall(WallRefusal::Unconfigured));
    };

    let Some(secret) = services
        .connectors()
        .signing_secret(admin, provider)
        .await
        .map_err(Refusal::at(EVENT_PLATFORM))?
    else {
        return Err(wall(WallRefusal::Unconfigured));
    };

    checked(
        services,
        scheme,
        &secret,
        scheme.signature_header(),
        scheme.timestamp_header(),
        headers,
        body,
    )
}

/// Verified bytes and the workspace whose secret authorized them. A deployment
/// signing key can authorize any mapped installation of its provider.
pub(crate) struct ProvenEvent {
    pub(crate) body: Bytes,
    signing_workspace: Option<Uuid7>,
}

impl ProvenEvent {
    pub(crate) fn authorize(&self, mapped: Option<Uuid7>) -> Result<Option<Uuid7>, Refusal> {
        if self.signing_workspace.is_some() && self.signing_workspace != mapped {
            return Err(wall(WallRefusal::Signature));
        }
        Ok(mapped)
    }
}

/// Verifies an `EventProducer::AppEvent` delivery (`Linear`, `Jira`, `Zoho`).
///
/// Uses per-workspace webhook secrets (`Jira`, `Zoho`) when the account maps to
/// a workspace, or the platform `<provider>-app` signing secret for
/// platform-wide providers (`Linear`). Verification always runs over untouched
/// raw bytes before routing; unmapped tenant webhooks fail closed with uniform
/// `401 UZ-WH-010` without probing platform `<provider>-app` vault bags.
///
/// # Errors
/// `UZ-WH-020` when a platform provider holds no signing secret, `UZ-WH-010` on
/// mismatch or unmapped tenant webhook.
pub(crate) async fn verified_app_event_delivery<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    scheme: Scheme,
    account_hint: Option<&str>,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<ProvenEvent, Refusal> {
    if let Some(account_id) = account_hint
        && let Some(workspace) = services
            .ingress()
            .installation_workspace(provider.id(), account_id)
            .await
            .map_err(Refusal::at(EVENT_PLATFORM))?
        && let Some(secret) = services
            .connectors()
            .workspace_webhook_secret(&workspace, provider)
            .await
            .map_err(Refusal::at(EVENT_PLATFORM))?
    {
        let proof = checked(
            services,
            scheme,
            &secret,
            scheme.signature_header(),
            scheme.timestamp_header(),
            headers,
            body,
        )?;
        return Ok(ProvenEvent {
            body: proof.body,
            signing_workspace: Some(workspace),
        });
    }

    // Workspace-scoped webhook providers hold per-workspace signing secrets
    // rather than a platform-wide `<provider>-app` signing_secret. Fail closed
    // with uniform `401 UZ-WH-010` without probing platform vault bags.
    if is_workspace_scoped_webhook(provider) {
        return Err(wall(WallRefusal::Signature));
    }

    let proof = verified_connector_events(services, provider, scheme, headers, body).await?;
    Ok(ProvenEvent {
        body: proof.body,
        signing_workspace: None,
    })
}

fn is_workspace_scoped_webhook(provider: Provider) -> bool {
    provider.event_ingress().is_some_and(|ingress| {
        matches!(
            ingress.lifecycle,
            WebhookLifecycle::WorkspaceDynamic | WebhookLifecycle::WorkspaceManual
        )
    })
}

/// Proves an App delivery under `scheme` against the deployment's own App
/// secret.
///
/// # Errors
/// As [`proven`].
pub(crate) async fn verified_app<D: IngressPlane>(
    services: &Arc<D>,
    scheme: Scheme,
    secret_key: &str,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<ProvenApp, Refusal> {
    proven(
        services,
        scheme,
        secret_key,
        scheme.signature_header(),
        scheme.timestamp_header(),
        headers,
        body,
    )
    .await
}

/// Proves an approval callback against the deployment's approval secret.
///
/// Verified under [`Scheme::SlackV0`], which is not an approximation: the
/// construction is `v0` `:` timestamp `:` body behind a `v0=` prefix,
/// byte-for-byte the Slack scheme, because the sender IS Slack —
/// an interactive payload from a button an approver pressed. Only the header
/// names differ, and this daemon publishes its own for them.
///
/// Reusing the scheme rather than declaring a fourth is the whole point: a
/// second copy of the same construction is a second thing to get wrong, and the
/// `scheme_matrix` suite already proves this one against its fixtures.
///
/// # Errors
/// As [`proven`].
pub(crate) async fn verified_approval<D: IngressPlane>(
    services: &Arc<D>,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<ProvenApp, Refusal> {
    proven(
        services,
        Scheme::SlackV0,
        APPROVAL_IDENTITY,
        HEADER_APPROVAL_SIGNATURE,
        Some(HEADER_APPROVAL_TIMESTAMP),
        headers,
        body,
    )
    .await
}

#[cfg(test)]
mod scope_tests {
    use super::{Bytes, ProvenEvent};
    use af_core::id::{ENTROPY_LEN, Uuid7};

    #[test]
    fn workspace_signatures_authorize_only_their_mapped_workspace()
    -> Result<(), Box<dyn std::error::Error>> {
        let first = Uuid7::encode(jiff::Timestamp::UNIX_EPOCH, [1; ENTROPY_LEN])?;
        let other = Uuid7::encode(jiff::Timestamp::UNIX_EPOCH, [2; ENTROPY_LEN])?;
        let proof = ProvenEvent {
            body: Bytes::new(),
            signing_workspace: Some(first.clone()),
        };
        assert_eq!(
            proof.authorize(Some(first.clone())).ok().flatten(),
            Some(first)
        );
        for route in [Some(other), None] {
            assert_eq!(
                proof.authorize(route).err().map(|refusal| refusal.status()),
                Some(http::StatusCode::UNAUTHORIZED)
            );
        }
        Ok(())
    }
}
