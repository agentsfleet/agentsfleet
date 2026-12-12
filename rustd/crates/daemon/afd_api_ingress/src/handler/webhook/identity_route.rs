//! `POST /v1/auth/identity-events/clerk` — the signup event that opens an account.
//!
//! An Svix-signed `user.created` from the identity provider becomes a personal
//! account, and a replay of the same delivery answers exactly as the first did.
//!
//! # Why this is in the ingress plane and not the tenant one
//!
//! Its path sits in the auth family, but nothing about it is bearer-proven:
//! the caller is a vendor, and what it presents is a signature over the body.
//! That is this plane's definition, and the router already splits one family
//! across two planes for the same reason on the connector routes.
//!
//! # A missing secret refuses exactly as every sibling refuses it
//!
//! A 500 here would keep an unauthenticated caller from learning that this
//! deployment configured no secret, and this route deliberately does not
//! answer one.
//!
//! The status was never the signal: an absent secret and a bad signature both
//! answer 401 across this whole family, and what tells them apart is the code in
//! the body — `UZ-WH-020` against `UZ-WH-010`. Every sibling already carries
//! that distinction, so answering 500 on this one route would not close the leak;
//! it would only mark this route as the special one, which is a louder signal
//! than the code it was meant to hide. If the leak is worth closing it is worth
//! closing for the family, in one change, rather than here.
//!
//! # Why `user.deleted` evicts caches without deleting the account
//!
//! Acting destructively on `user.deleted` would tear an account down. That is a
//! destructive path with its own blast radius and it is not part of opening an
//! account; serving it under cover of this route would land a delete nobody
//! reviewed. Instead, `user.deleted` immediately evicts this replica's live
//! capability and API-key verification caches for the deleted subject (preventing
//! cached credentials from lingering up to the 60 s TTL) and answers 200
//! `ignored` so the provider does not retry while the gap remains visible.

use std::sync::Arc;

use af_core::error_code;
use af_observability::metrics::label::fleet::SignupFailure;
use af_observability::producers;
use af_webhook::vendor::svix::{self, SvixHeaders, SvixSecret};
use af_webhook::{Refusal as WallRefusal, Verdict};
use afd_auth::principal::Subject;
use afd_auth::scope::signup_owner_claim;
use axum::extract::State;
use axum::response::{IntoResponse as _, Response};
use axum::{Json, body::Bytes};
use http::{HeaderMap, StatusCode};

use crate::handler::Refusal;
use crate::services::{IngressPlane, SignupMetadata as _, Signups as _};
use afd_api_wire::ingress::IdentityAnswer;
use afd_identity::MetadataUnwritten;
use afd_tenant::signup::{NewAccount, personal_tenant_name};

use super::Ignored;
use super::identity_event::IdentityEvent;
use super::text;
use super::verify::wall;

/// The scoped event a failed bootstrap is logged under.
const EVENT_BOOTSTRAP: &str = "identity_signup_bootstrap_failed";

/// What the log calls a tenant that never reached the identity provider.
const EVENT_WRITEBACK: &str = "identity_metadata_writeback_failed";

/// The event type that opens an account.
const EVENT_USER_CREATED: &str = "user.created";

/// The event type signalling a user was removed at the identity provider.
const EVENT_USER_DELETED: &str = "user.deleted";

/// What the identity provider is told when it could not take the writeback.
///
/// It reads this on a delivery it will send again: the account is open, and
/// the redelivery is what finishes it.
const DETAIL_WRITEBACK_UNREACHABLE: &str =
    "The account is open; its tenant did not reach the identity provider. Retry the delivery.";

/// What a caller is told when the body is not an event this route can read.
const DETAIL_UNREADABLE: &str = "The request body is not an identity event";

/// What a caller is told when the event carries no address to open an account
/// under.
///
/// One sentence for both "no primary address" and "an address with no local
/// part", because they are one fault to whoever has to fix it: the provider
/// sent a person this daemon cannot name.
const DETAIL_NO_ADDRESS: &str = "The identity event carries no usable primary email address";

/// The refusal for a primary address the provider has not verified. An invite
/// is accepted by matching this address, so an unproven one would let anyone
/// who typed someone else's address join that person's teams.
const DETAIL_UNVERIFIED_ADDRESS: &str =
    "The identity event's primary email address is not verified";

/// `POST /v1/auth/identity-events/clerk`.
///
/// # Errors
/// `UZ-WH-020` for a deployment with no configured secret, `UZ-WH-010` for a
/// signature that did not match, `UZ-WH-011` for one outside its window,
/// `UZ-REQ-001` for a verified body
/// this route cannot read as an event or that names no usable address, and
/// `UZ-AUTH-004` for an account opened whose tenant could not reach the
/// identity provider, which the provider's redelivery finishes.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/auth/identity-events/clerk",
    tag = afd_http::openapi::tag::IDENTITY_EVENTS,
    operation_id = "auth_identity_event_clerk",
    summary = "Receive a Clerk account event",
    description = concat!(
        "Receives signed account events from Clerk. A `user.created` event ",
        "creates the user's account and default workspace. Repeated events ",
        "return `created:false`. Unsupported event types return 200 with ",
        "`status: ignored`. ",
    ),
    request_body(content = serde_json::Value, description = afd_http::openapi::DELIVERY),
    params(
        ("svix-id" = String, Header, description = "Svix message identifier (used for deduplication and signature binding)."),
        ("svix-timestamp" = String, Header, description = "Unix timestamp of the Svix delivery (used for replay protection)."),
        ("svix-signature" = String, Header, description = "Space-separated list of Svix v1 signatures."),
    ),
    responses(
        (status = 200, description = "The account the event opened or found, or a delivery not acted on", body = IdentityAnswer<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 401, description = afd_http::openapi::UNVERIFIED),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn receive<D: IngressPlane>(
    State(services): State<Arc<D>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    // Nothing below this line reads the body as anything but bytes until the
    // signature has been checked over the whole of it.
    let Some(stored) = services.identity_webhook_secret() else {
        return Err(wall(WallRefusal::Unconfigured));
    };
    // An absent or malformed secret is unconfigured: verification cannot run.
    let Some(secret) = std::str::from_utf8(stored.expose())
        .ok()
        .and_then(SvixSecret::parse)
    else {
        return Err(wall(WallRefusal::Unconfigured));
    };

    // Absent headers resolve to empty rather than short-circuiting, because the
    // vendored verifier already refuses an empty field as `Signature`.
    let presented = SvixHeaders {
        id: text(&headers, svix::ID_HEADER).unwrap_or_default(),
        timestamp: text(&headers, svix::TIMESTAMP_HEADER).unwrap_or_default(),
        signature: text(&headers, svix::SIGNATURE_HEADER).unwrap_or_default(),
    };

    match svix::verify_at(&secret, presented, &body, services.now().as_second()) {
        Verdict::Verified => {}
        Verdict::Refused(refusal) => {
            if let Some(reason) = signup_failure(refusal) {
                producers::fleet::signup_failed(reason);
            }
            return Err(wall(refusal));
        }
    }

    let event: IdentityEvent = serde_json::from_slice(&body)
        .map_err(|_unreadable| Refusal::coded(error_code::INVALID_REQUEST, DETAIL_UNREADABLE))?;

    if event.kind != EVENT_USER_CREATED {
        if event.kind == EVENT_USER_DELETED {
            let delivery_id = presented.id;
            match Subject::new(&event.data.id) {
                Ok(subject) => {
                    services.on_user_deleted(&subject).await;
                    tracing::info!(
                        provider = "clerk",
                        delivery_id,
                        event = "identity_user_deleted_cache_evicted"
                    );
                }
                Err(_) => {
                    let code = error_code::INVALID_REQUEST.as_str();
                    tracing::warn!(
                        error_code = code,
                        delivery_id,
                        event = "identity_user_deleted_invalid_subject"
                    );
                }
            }
        }
        // 200 and a reason, never a 4xx — an event this daemon serves no rule
        // for is a correctly-signed delivery, and answering an error would put
        // it in the provider's retry queue forever.
        return Ok((
            StatusCode::OK,
            Json(IdentityAnswer::Ignored(Ignored {
                ignored: event.kind.as_str().into(),
            })),
        )
            .into_response());
    }

    let email = event.data.verified_email().map_err(|reason| {
        producers::fleet::signup_failed(reason);
        let detail = if reason == SignupFailure::UnverifiedEmail {
            DETAIL_UNVERIFIED_ADDRESS
        } else {
            DETAIL_NO_ADDRESS
        };
        Refusal::coded(error_code::INVALID_REQUEST, detail)
    })?;
    // An address with no local part is the same fault as no address at all —
    // see `signup::personal_tenant_name` on why this refuses rather than
    // substituting a name.
    let Some(tenant_name) = personal_tenant_name(email) else {
        return Err(Refusal::coded(
            error_code::INVALID_REQUEST,
            DETAIL_NO_ADDRESS,
        ));
    };

    let display_name = event.data.display_name();
    let opened = services
        .signups()
        .bootstrap(
            NewAccount {
                oidc_subject: &event.data.id,
                email,
                display_name: display_name.as_deref(),
            },
            tenant_name,
            services.now(),
        )
        .await
        .inspect_err(|_refused| producers::fleet::signup_failed(SignupFailure::DatabaseError))
        .map_err(Refusal::at(EVENT_BOOTSTRAP))?;

    // The tenant row exists; the provider does not know about it yet. Until it
    // does, this person's next session token carries no `tenant_id` and every
    // call they make is refused for want of a tenant — so the write happens
    // here, before the 200, on a replay too: a redelivery is how a write that
    // could not reach the provider is finished.
    write_back(&services, &event.data.id, opened.tenant_id.as_str()).await?;

    // 200 either way, and the flag says which. A replay is not a conflict: the
    // provider is right to retry and a 409 would put a delivery it cannot
    // change into its retry queue forever.
    Ok((
        StatusCode::OK,
        Json(IdentityAnswer::Opened(
            afd_api_wire::ingress::AccountOpened {
                workspace_id: opened.workspace_id.into(),
                workspace_name: opened.workspace_name.into(),
                created: opened.created,
            },
        )),
    )
        .into_response())
}

/// Tells the identity provider which tenant the account resolved to.
///
/// A provider that could not be reached refuses the delivery with a 503, so
/// the provider sends it again. That is safe because the tenant row is already
/// committed: the redelivery takes `bootstrap`'s replay path, opens nothing
/// new, and reaches this write once more, which is the repair. Svix retries at
/// 5 s, 5 min, 30 min, 2 h, 5 h and 10 h twice.
///
/// A provider that refused this daemon's credential or no longer knows the
/// subject is answered 200, since a redelivery cannot change either answer:
/// the first is an operator's `CLERK_SECRET_KEY` to fix, and the second a
/// person deleted since the event. Every failure is LOGGED with the tenant and
/// counted, because a silent one leaves an operator nothing to repair from.
///
/// # Errors
/// [`error_code::AUTH_UNAVAILABLE`] when the provider could not be reached.
async fn write_back<D: IngressPlane>(
    services: &Arc<D>,
    subject: &str,
    tenant_id: &str,
) -> Result<(), Refusal> {
    let Ok(subject) = Subject::new(subject) else {
        // A blank subject cannot address a write. `bootstrap` already opened
        // the account under it, so this is the provider sending something the
        // account model tolerated and the API cannot use; a redelivery would
        // carry the same subject.
        tracing::warn!(event = EVENT_WRITEBACK, reason = "blank subject");
        return Ok(());
    };
    let Err(unwritten) = services
        .signup_metadata()
        .write_signup(&subject, tenant_id, &signup_owner_claim())
        .await
    else {
        return Ok(());
    };
    producers::fleet::signup_failed(SignupFailure::WritebackFailed);
    // Hoisted out of the macro: `tracing`'s `log` feature is on across this
    // workspace, so a call inside an event field compiles twice.
    let reason = unwritten.to_string();
    let redelivered = unwritten == MetadataUnwritten::Unreachable;
    // Every kind leaves the account without its tenant claim, but the registry's
    // code says the provider is unavailable, which is true of an unreachable
    // provider alone. A refusal the provider answered is not an outage, and the
    // registry has no narrower code for it, so that line carries its reason and
    // no code rather than one that sends on-call to the provider's reachability.
    let error_code = redelivered.then(|| error_code::AUTH_UNAVAILABLE.as_str());
    {
        let (event, message) = (
            &EVENT_WRITEBACK,
            format_args!(
                "the account exists but its tenant did not reach the identity provider; \
         the person's next token carries none until a redelivery or an operator \
         writes it"
            ),
        );
        tracing::warn!(message, event, error_code, tenant_id, reason, redelivered);
    };
    if redelivered {
        return Err(Refusal::coded(
            error_code::AUTH_UNAVAILABLE,
            DETAIL_WRITEBACK_UNREACHABLE,
        ));
    }
    Ok(())
}

/// The signup reason a wall refusal counts under, where it counts as one.
///
/// `Unconfigured` is deliberately not one: it is answered BEFORE anything is
/// verified, because this deployment named no secret — an operator's
/// misconfiguration rather than a delivery that failed, and counting it as a
/// signup failure would put a deployment fault in the funnel that measures
/// senders.
const fn signup_failure(refusal: WallRefusal) -> Option<SignupFailure> {
    match refusal {
        WallRefusal::Signature => Some(SignupFailure::BadSignature),
        WallRefusal::StaleTimestamp => Some(SignupFailure::StaleTimestamp),
        WallRefusal::Unconfigured => None,
    }
}
