//! Public CLI OAuth discovery and identity webhooks.

use super::{Guard, NONE, RouteClass, RouteMeta, Scopes, Verb};

/// Authentication discovery and identity provider webhooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthRoute {
    /// `GET /v1/auth/cli-config` — public OAuth 2.0 config (`issuer`, `client_id`, `app_url`)
    /// for `agentsfleet login`. Zero database queries.
    CliConfig,
    /// The identity provider's own event delivery.
    IdentityEventClerk,
}

impl AuthRoute {
    /// Every auth route.
    pub const ALL: &'static [Self] = &[Self::CliConfig, Self::IdentityEventClerk];

    /// The verbs this route identity serves.
    #[must_use]
    pub const fn verbs(self) -> &'static [Verb] {
        match self {
            Self::CliConfig => &[Verb::Get],
            Self::IdentityEventClerk => &[Verb::Post],
        }
    }

    /// Open for public non-secret OAuth discovery; payload-signed for identity webhooks.
    #[must_use]
    pub const fn meta(self) -> RouteMeta {
        let (guard, template) = match self {
            Self::CliConfig => (Guard::Open, "/v1/auth/cli-config"),
            Self::IdentityEventClerk => (Guard::PayloadSigned, "/v1/auth/identity-events/clerk"),
        };
        RouteMeta::new(guard, RouteClass::Api, template, Scopes::Always(NONE))
    }
}
