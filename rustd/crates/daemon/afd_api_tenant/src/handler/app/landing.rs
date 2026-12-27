//! Where a person is sent once a connector callback has done its work.
//!
//! # A 200 when no page can be named
//!
//! The grant is sealed and the connection is live by the time the destination
//! is built, so failing the request would tell a person their connect did not
//! work when it did, and the next thing they would do is press Connect again.
//! So this answers `200` with `{"status":"connected"}` instead.

use afd_api_wire::app::{Connected, STATUS_CONNECTED, STATUS_NOT_CONNECTED};
use afd_app::{Provider, callback};
use axum::Json;
use axum::response::{IntoResponse as _, Response};
use http::{StatusCode, header};

use crate::services::TenantPlane;

/// Where a person lands once the connect has finished.
///
/// A redirect to the organization Apps & tools page anchored to the provider,
/// or a `200` saying the grant landed when no such page can be named.
pub(super) fn connected<D: TenantPlane>(services: &D, provider: Provider) -> Response {
    found(&callback::connected_url(services.dashboard(), provider)).unwrap_or_else(sealed)
}

/// Where a person lands once an unsubscribe callback has disconnected the provider.
pub(super) fn disconnected<D: TenantPlane>(services: &D, provider: Provider) -> Response {
    found(&callback::connected_url(services.dashboard(), provider)).unwrap_or_else(unsubscribed)
}

/// The unsubscribe landed and there is nowhere to send the person.
fn unsubscribed() -> Response {
    (
        StatusCode::OK,
        Json(Connected {
            status: STATUS_NOT_CONNECTED.into(),
        }),
    )
        .into_response()
}

/// A redirect to `destination`, when it can be written as a header.
///
/// 302: a browser follows it with a GET, and the destination serves only GET.
// `None` rather than a fallback response: a URL this daemon composed through
// `url` is already in the header's alphabet, so an unwritable one is a bug in
// that composer, answered by [`sealed`].
fn found(destination: &str) -> Option<Response> {
    let location = header::HeaderValue::from_str(destination).ok()?;
    Some((StatusCode::FOUND, [(header::LOCATION, location)]).into_response())
}

/// The connect landed and there is nowhere to send the person.
fn sealed() -> Response {
    (
        StatusCode::OK,
        Json(Connected {
            status: STATUS_CONNECTED.into(),
        }),
    )
        .into_response()
}
