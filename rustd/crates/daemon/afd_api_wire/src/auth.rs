//! Public OAuth 2.0 discovery payload for `agentsfleet login`.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// `GET /v1/auth/cli-config` — public OAuth 2.0 parameters for `agentsfleet login`.
///
/// Serves only non-secret public identifiers (`issuer`, `client_id`, `app_url`)
/// read from `agentsfleetd.toml` (`[identity]` and `[server]`). Zero database
/// queries and zero credentials.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliConfigResponse<'a> {
    /// `OpenID` Connect issuer base URL (e.g. `https://clerk.agentsfleet.net`).
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    #[serde(borrow)]
    pub issuer: Cow<'a, str>,
    /// Public OAuth 2.0 client identifier for the `agentsfleet` CLI.
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    #[serde(borrow)]
    pub client_id: Cow<'a, str>,
    /// Public `agentsfleet` web application origin (e.g. `https://app.agentsfleet.net`).
    #[cfg_attr(feature = "openapi", schema(extensions(("x-stability" = json!("stable")))))]
    #[serde(borrow)]
    pub app_url: Cow<'a, str>,
}
