//! Public OAuth 2.0 discovery for `agentsfleet login`.
//!
//! `GET /v1/auth/cli-config` is `Guard::Open` (no caller proof required) because
//! it serves only non-secret public discovery parameters (`issuer`, `client_id`,
//! `app_url`) from `agentsfleetd.toml` with zero database reads. Caller
//! authentication happens subsequently via Clerk OAuth 2.0 (PKCE / RFC 8628)
//! and direct `OpenID` Connect (OIDC) `id_token` Bearer authentication.

use std::borrow::Cow;
use std::sync::Arc;

use af_core::error_code;
use afd_api_wire::auth::CliConfigResponse;
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse as _, Response};
use http::{HeaderValue, StatusCode, header};

use crate::handler::Refusal;
use crate::services::TenantPlane;

const DETAIL_CLI_OAUTH_UNCONFIGURED: &str = "CLI OAuth login is not configured on this deployment";

/// `GET /v1/auth/cli-config` — returns public OAuth 2.0 discovery parameters
/// (`issuer`, `client_id`, `app_url`) for `agentsfleet login`.
///
/// Serves only non-secret public configuration from `agentsfleetd.toml` and runs
/// zero database queries. Fails closed with `503` if `[identity] client_id` is unset.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/auth/cli-config",
    tag = afd_http::openapi::tag::AUTHENTICATION,
    operation_id = "get_cli_auth_config",
    summary = "Get public CLI OAuth configuration",
    description = concat!(
        "Returns the public OpenID Connect issuer, OAuth 2.0 client identifier, and ",
        "web application origin for `agentsfleet login`. ",
        "Contains no secrets and reads no database tables.",
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = CliConfigResponse<'_>),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn cli_config<D: TenantPlane>(
    State(services): State<Arc<D>>,
) -> Result<Response, Refusal> {
    let Some(config) = services.cli_oauth_config() else {
        let error_code = error_code::AUTH_UNAVAILABLE.as_str();
        let event = "cli_oauth_config_unconfigured";
        tracing::warn!(event, error_code);
        return Err(Refusal::coded_sentence(
            error_code::AUTH_UNAVAILABLE,
            DETAIL_CLI_OAUTH_UNCONFIGURED.to_owned(),
        ));
    };
    Ok((
        StatusCode::OK,
        [(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        )],
        Json(CliConfigResponse {
            issuer: Cow::Borrowed(&config.issuer),
            client_id: Cow::Borrowed(&config.client_id),
            app_url: Cow::Borrowed(&config.app_url),
        }),
    )
        .into_response())
}
