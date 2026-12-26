//! Mention-producer handshake and admission for `POST /v1/apps/{provider}/events`.
//!
//! Split out of [`super`] so the route entry stays within the file-length cap.
//! Handles the pure handshake decision (`decide`), mention parsing/admission,
//! and the 200 acknowledgement shapes (`echoed`, `dropped`).

use af_core::json::non_empty_str;
use afd_api_wire::ingress::{EchoAnswer, EventsAnswer};
use afd_app::Provider;
use afd_app::registry::{EventIngress, Handshake};
use axum::Json;
use axum::body::Bytes;
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use crate::handler::mention::{self, Outcome, Parsed};
use crate::handler::{Refusal, webhook};
use crate::services::IngressPlane;

use super::REASON_UNREADABLE;

/// The scoped event a dropped delivery is logged under.
const EVENT_DROPPED: &str = "app_events_dropped";

/// The reason a handshake carrying no value to echo is dropped.
///
/// Answered as a drop rather than an echo of nothing: a provider that sent the
/// handshake kind without its value gets no proof of ownership either way, and
/// returning an empty string would look like one.
pub(super) const REASON_HANDSHAKE_EMPTY: &str = "handshake_missing_echo_value";

/// What a proved delivery earns, before any of it is rendered.
///
/// A verdict rather than a `Response`, for the reason
/// [`af_webhook::Verdict`] is one: the decision is a pure function of the
/// registry entry and the envelope, and a function that returned a rendered
/// response could only be tested by parsing HTTP back out of itself. Every
/// branch below is reachable in a unit test with no router, no datastore and no
/// signature.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Answer<'a> {
    /// Echo `value` back under `field`, which is what proves this endpoint.
    Echo {
        /// The key the provider looks for in the response.
        field: &'a str,
        /// Exactly the bytes the request carried under that key.
        value: &'a str,
    },
    /// Acknowledge and drop, recording why.
    Drop(&'static str),
}

/// What a verified envelope earns.
///
/// Total over [`Handshake`], so a provider whose handshake this daemon has no
/// arm for fails the build rather than falling through to a drop.
pub(super) fn decide<'e>(ingress: &EventIngress, envelope: &'e serde_json::Value) -> Answer<'e> {
    let Handshake::Echo(echo) = ingress.handshake else {
        // The provider performs no handshake, so every delivery it sends is a
        // real one, and deciding what a real one becomes is the producer's.
        return Answer::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    };

    if non_empty_str(envelope, echo.type_field) != Some(echo.type_value) {
        return Answer::Drop(webhook::REASON_UNSUPPORTED_EVENT);
    }

    // The handshake kind with no value under it proves nothing either way, and
    // echoing an empty string would look like it had.
    non_empty_str(envelope, echo.echo_field).map_or(Answer::Drop(REASON_HANDSHAKE_EMPTY), |value| {
        Answer::Echo {
            field: echo.echo_field,
            value,
        }
    })
}

/// Answers a proved delivery for a connector whose events are mentions.
///
/// A signed body that will not parse is acknowledged, not refused: the sender
/// is already authenticated, so a 4xx would retry-loop a delivery that will
/// parse no better the second time. The handshake is echoed only here, on this
/// side of the wall, so an unverified echo cannot confirm the path to a prober
/// or reflect bytes of its choosing. Any other envelope is parsed as a mention
/// and, past the drops, routed and admitted.
///
/// # Errors
/// A datastore that would not answer while resolving or admitting.
pub(super) async fn mentioned<D: IngressPlane>(
    services: &D,
    provider: Provider,
    ingress: &EventIngress,
    body: &Bytes,
) -> Result<Response, Refusal> {
    let Ok(envelope) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Ok(dropped(provider, body, REASON_UNREADABLE));
    };
    if let Answer::Echo { field, value } = decide(ingress, &envelope) {
        return Ok(echoed(field, value));
    }
    let asked = match mention::parse(envelope) {
        Parsed::Asked(asked) => asked,
        Parsed::Dropped(reason) => return Ok(dropped(provider, body, reason)),
    };
    Ok(match mention::admit(services, provider, &asked).await? {
        Outcome::Accepted(accepted) => {
            (StatusCode::OK, Json(EventsAnswer::Accepted(accepted))).into_response()
        }
        Outcome::Dropped(reason) => dropped(provider, body, reason),
    })
}

/// The 200 a handshake is answered with: the value, under its own field.
fn echoed(field: &str, value: &str) -> Response {
    (
        StatusCode::OK,
        Json(EventsAnswer::Echo(EchoAnswer {
            field: std::iter::once((field, value)).collect(),
        })),
    )
        .into_response()
}

/// The 200 a deliberately-dropped delivery answers with.
///
/// Logged as well as answered: the sender is an app that will never read this
/// response body, and an operator asking "why did my mention do nothing" has
/// only this line. The delivery's own bytes are NOT logged — Invariant 5 — so
/// the event carries the reason and a length, which is enough to tell a flood
/// of empty retries from a flood of real deliveries.
pub(super) fn dropped(provider: Provider, body: &Bytes, reason: &str) -> Response {
    // Hoisted: see the `tracing` note in the workspace Cargo.toml.
    let provider_id = provider.id();
    let body_bytes = body.len();
    {
        let (provider, event) = (&provider_id, &EVENT_DROPPED);
        tracing::info!(provider, body_bytes, reason, event);
    };
    (
        StatusCode::OK,
        Json(EventsAnswer::Ignored(webhook::Ignored {
            ignored: reason.into(),
        })),
    )
        .into_response()
}
