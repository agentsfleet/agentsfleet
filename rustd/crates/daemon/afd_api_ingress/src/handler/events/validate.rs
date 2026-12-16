//! `GET /v1/connectors/{provider}/events` — webhook URL liveness probe.

use af_core::error_code;
use afd_api_wire::ingress::EventsAnswer;
use axum::Json;
use axum::extract::Path;
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use crate::handler::{Refusal, provider_of, webhook};

use super::DETAIL_NO_EVENT_INGRESS;

/// `GET /v1/connectors/{provider}/events` — responds `200 OK` to URL validation
/// probes for providers that verify new webhook URLs on registration (`Zoho Desk`).
///
/// # Errors
/// `UZ-CONN-004` for unknown connectors or providers that do not send `GET`
/// validation probes.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/connectors/{provider}/events",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "connector_events_validate",
    summary = "Validate connector webhook endpoint",
    description = "Responds 200 OK to GET URL validation probes for providers that verify webhook URLs on registration (Zoho Desk). Refuses other providers with 404.",
    params(
        afd_http::openapi::path::Provider,
    ),
    responses(
        (status = 200, description = "Webhook endpoint validated", body = EventsAnswer<'_>),
        (status = 401, description = afd_http::openapi::UNVERIFIED),
        (status = 404, description = "Provider does not accept GET validation probes"),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn validate(Path(segment): Path<String>) -> Result<Response, Refusal> {
    let provider = provider_of(&segment)?;
    if provider
        .event_ingress()
        .is_some_and(|ingress| ingress.validation_get)
    {
        return Ok((
            StatusCode::OK,
            Json(EventsAnswer::Ignored(webhook::Ignored {
                ignored: "validated".into(),
            })),
        )
            .into_response());
    }
    Err(Refusal::coded(
        error_code::CONNECTOR_UNKNOWN,
        DETAIL_NO_EVENT_INGRESS,
    ))
}
