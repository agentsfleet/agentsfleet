//! `POST /v1/apps/{provider}/events` — a connector's inbound deliveries.
//!
//! The return direction of the connector family. Every other route here is this
//! deployment CALLING a provider or a person configuring one; this is a
//! provider calling us, and it is authenticated the way every inbound surface
//! in this daemon is — by a signature over the body, and by nothing else. No
//! bearer, no session, and no workspace in the path to read a secret for: the
//! secret belongs to the app registration this deployment owns, one for every
//! workspace that installed it.
//!
//! # Nothing here names a provider
//!
//! The path segment is parsed to a [`Provider`] at the edge, and everything
//! after that reads from the registry:
//!
//! ```text
//!   {provider} ──► Provider::event_ingress()  ──► None  → UZ-APP-004
//!                          │
//!                          ├─ Scheme::for_source(provider.id())  the wall
//!                          ├─ signing_secret(admin, provider)    the secret
//!                          └─ Handshake                          the answer
//! ```
//!
//! So a connector that delivers events is one arm in
//! [`afd_app::Provider::event_ingress`] plus its
//! [`af_webhook::Scheme`] entry. This file does not change, and neither does
//! the route: `/v1/apps/slack/events` is what Slack posts to today, and
//! the template that serves it serves the next one too.
//!
//! # What this route carries
//!
//! The wall and the handshake for every connector that delivers events, and
//! the producer its registry entry names. A chat connector's
//! [`EventProducer::Mention`] hands the proved body to
//! [`super::mention`], which routes a mention of the bot to one fleet and
//! admits it; every other event is acknowledged with the reason it was not
//! acted on. The producer is chosen by the registry entry, not by name, so
//! this file still names no provider.
//!
//! # Why almost every answer is a 200
//!
//! A provider retries a delivery it did not get a 2xx for, and disables an
//! endpoint that keeps failing. Past the signature there is nothing a sender
//! could fix by being told — a body this daemon does not act on is not the
//! sender's mistake — so everything the wall passes is acknowledged with its
//! reason logged. An error status would make Slack retry-loop the same
//! delivery.
//!
//! The exceptions are the two things a sender or an operator genuinely
//! controls: a path naming no connector and a signature
//! that did not verify.

use std::sync::Arc;

use af_core::error_code;
use af_validate::{Sentences, nul_free};
use af_webhook::Scheme;
use afd_app::Provider;
use afd_app::registry::{EventIngress, EventProducer};
use axum::body::Bytes;
use axum::extract::{Path, Query, State, rejection::QueryRejection};
use axum::response::Response;
use http::HeaderMap;
use tracing::Instrument as _;

use crate::handler::{Refusal, webhook};
use crate::services::IngressPlane;

use super::provider_of;
#[cfg(feature = "openapi")]
use afd_api_wire::ingress::{EventsAnswer, FannedOut};

mod inbound;
mod mention;
mod validate;

pub(crate) use self::inbound::{REASON_SELF_LOOP, contains_self_marker, log_self_loop};
use self::mention::dropped;
#[cfg(test)]
use self::mention::{Answer, REASON_HANDSHAKE_EMPTY, decide};
#[cfg(feature = "openapi")]
pub(crate) use self::validate::__path_validate;
pub(crate) use self::validate::validate;

/// The refusal an app that delivers no events earns.
///
/// Distinct from an unknown provider: this one IS shipped and connectable, it
/// simply has no inbound surface. An operator who pointed a vendor's webhook
/// configuration at the wrong app reads the difference in the code.
const DETAIL_NO_EVENT_INGRESS: &str = "This app delivers no events.";

/// The reason a signed body that is not a JSON object is dropped.
pub(super) const REASON_UNREADABLE: &str = "unreadable_body";

/// Maximum length for an optional external provider `account_id` query hint
/// (Jira cloud UUIDs and Zoho org IDs are well under 256 bytes).
// limit: CN09
const MAX_ACCOUNT_ID_BYTES: usize = 256;
const DETAIL_EVENTS_QUERY: &str = "Malformed app events query parameters.";
const DETAIL_EVENTS_ACCOUNT_ID: &str = "account_id must be a NUL-free string of at most 256 bytes.";
const EVENTS_QUERY_BOUNDS: Sentences = Sentences::new(
    &[("account_id", DETAIL_EVENTS_ACCOUNT_ID)],
    DETAIL_EVENTS_QUERY,
);

/// Optional query parameters on `/v1/apps/{provider}/events`.
#[derive(Debug, Default, serde::Deserialize, garde::Validate)]
pub(crate) struct EventsQuery {
    #[serde(default)]
    #[garde(inner(length(max = MAX_ACCOUNT_ID_BYTES), custom(nul_free)))]
    pub(crate) account_id: Option<String>,
}

/// `POST /v1/apps/{provider}/events`.
///
/// # Errors
/// `UZ-REQ-001` for a malformed query string, `UZ-APP-004` for a path naming
/// no shipped app or one that delivers no events; and the wall's own
/// refusals — `UZ-WH-020` for a deployment holding no signing secret for this
/// app, `UZ-WH-010` for a signature that did not match, `UZ-WH-011` for
/// one outside its window.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/apps/{provider}/events",
    tag = afd_http::openapi::tag::APPS,
    operation_id = "receive_app_events",
    summary = "Receive provider app events",
    description = concat!(
        "Receives signed inbound events for connected apps (`github`, `slack`, `linear`, ",
        "`jira`, `zoho`); users do not call this endpoint. Invalid signatures return 401 ",
        "`UZ-WH-010`; stale Slack timestamps outside five minutes return `UZ-WH-011`. ",
        "Handshakes echo their challenge or return `pong`, accepted single-fleet events ",
        "return `200` with a turn identifier, fanned-out GitHub App deliveries return `202`, ",
        "and unhandled deliveries return `200` with their ignore reason.",
    ),
    request_body(content = serde_json::Value, description = afd_http::openapi::DELIVERY),
    params(
        afd_http::openapi::path::Provider,
        ("account_id" = Option<String>, Query, description = "Optional provider account identifier for tenant-scoped webhook routing."),
        ("X-Slack-Signature" = Option<String>, Header, description = "Slack request signature supplied by Slack."),
        ("X-Slack-Request-Timestamp" = Option<String>, Header, description = "Slack delivery time in Unix seconds. Values outside 5 minutes are rejected."),
        ("X-GitHub-Event" = Option<String>, Header, description = "GitHub event type (`ping`, `pull_request`, `issue_comment`, `workflow_run`, `check_run`, or `deployment_status`)."),
        ("X-GitHub-Delivery" = Option<String>, Header, description = "Delivery identifier supplied by GitHub."),
        ("X-Hub-Signature-256" = Option<String>, Header, description = "GitHub Hash-based Message Authentication Code (HMAC)-SHA256 of the raw body, prefixed with `sha256=`."),
    ),
    responses(
        (status = 200, description = "A handshake echo or pong, an ignored delivery with its reason, or an accepted delivery with its turn identifier", body = EventsAnswer<'_>),
        (status = 202, description = "The delivery fanned out to the fleets it matched", body = FannedOut),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 401, description = afd_http::openapi::UNVERIFIED),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn receive<D: IngressPlane>(
    State(services): State<Arc<D>>,
    Path(segment): Path<String>,
    query: Result<Query<EventsQuery>, QueryRejection>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    let Query(raw_query) = query.map_err(|_bad| Refusal::malformed(DETAIL_EVENTS_QUERY))?;
    let query = garde::Unvalidated::new(raw_query)
        .validate()
        .map_err(|report| Refusal::malformed(EVENTS_QUERY_BOUNDS.pick(&report)))?;
    let provider = provider_of(&segment)?;

    // Before the hash and before the vault, so a path naming a connector with
    // no inbound surface costs a match rather than a decrypt — and a prober
    // cannot measure which connectors this deployment has configured by timing
    // the difference. A connector whose deliveries this daemon ships no
    // signature scheme for has no inbound surface either: nothing it sent
    // could be verified.
    let Some((ingress, scheme)) = provider
        .event_ingress()
        .zip(Scheme::for_source(provider.id()))
    else {
        return Err(Refusal::coded(
            error_code::APP_UNKNOWN,
            DETAIL_NO_EVENT_INGRESS,
        ));
    };

    dispatch_event(
        &services,
        provider,
        &ingress,
        scheme,
        query.account_id.as_deref(),
        &headers,
        body,
    )
    .await
}

async fn dispatch_event<D: IngressPlane>(
    services: &Arc<D>,
    provider: Provider,
    ingress: &EventIngress,
    scheme: Scheme,
    account_id: Option<&str>,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response, Refusal> {
    match ingress.producer {
        EventProducer::Mention => {
            // Nothing above this line has read the body as anything but bytes.
            let provider_id = provider.id();
            let proven = webhook::verified_app_events(services, provider, scheme, headers, body)
                .instrument(tracing::info_span!(
                    "app.webhook.verify",
                    provider = provider_id
                ))
                .await?;
            mention::mentioned(&**services, provider, ingress, &proven.body).await
        }
        EventProducer::AppEvent => {
            inbound::receive(services, provider, scheme, account_id, headers, body).await
        }
        EventProducer::GitHubApp => {
            webhook::github_app::receive(services, scheme, headers, body).await
        }
    }
}

#[cfg(test)]
mod tests;
