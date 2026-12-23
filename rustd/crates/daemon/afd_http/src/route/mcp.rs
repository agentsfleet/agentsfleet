//! The Model Context Protocol (MCP) endpoint, and where an app learns to sign in.

use afd_auth::Scope;

use super::{Guard, NONE, RouteClass, RouteMeta, Scopes, Verb};

/// The MCP server's path, which its public address always ends in.
pub const MCP_PATH: &str = "/mcp";

/// Where RFC 9728 puts the discovery document of a resource at [`MCP_PATH`].
pub const MCP_DISCOVERY_PATH: &str = "/.well-known/oauth-protected-resource/mcp";

/// The endpoint and its two discovery addresses, mounted only in a deployment
/// that names the server's public address.
///
/// Outside `/v1`: RFC 9728 fixes the discovery path, and MCP negotiates its own
/// version.
///
/// Both discovery addresses are [`Guard::Open`], because an app reads them
/// before it has a token. They hold only public configuration and read no
/// datastore; the caller is proven later, by [`Guard::McpBearer`] on the
/// endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum McpRoute {
    /// `POST /mcp`: every call an app makes.
    Endpoint,
    /// The discovery document, at the address the resource's own path derives.
    Discovery,
    /// The same document at the root, which apps try when the first is absent.
    DiscoveryRoot,
}

impl McpRoute {
    /// Every MCP route.
    pub const ALL: &'static [Self] = &[Self::Endpoint, Self::Discovery, Self::DiscoveryRoot];

    /// The verbs this route identity serves. With no session, there is no stream
    /// for a `GET` to open and nothing for a `DELETE` to end.
    #[must_use]
    pub const fn verbs(self) -> &'static [Verb] {
        match self {
            Self::Endpoint => &[Verb::Post],
            Self::Discovery | Self::DiscoveryRoot => &[Verb::Get],
        }
    }

    /// The endpoint needs `fleet:read`, the least any tool needs; each tool's own
    /// scope is checked on the route it runs through.
    #[must_use]
    pub const fn meta(self) -> RouteMeta {
        let (guard, template, scopes) = match self {
            Self::Endpoint => (
                Guard::McpBearer,
                MCP_PATH,
                Scopes::Always(&[Scope::FleetRead]),
            ),
            Self::Discovery => (Guard::Open, MCP_DISCOVERY_PATH, Scopes::Always(NONE)),
            Self::DiscoveryRoot => (
                Guard::Open,
                "/.well-known/oauth-protected-resource",
                Scopes::Always(NONE),
            ),
        };
        RouteMeta::new(guard, RouteClass::Api, template, scopes)
    }
}
