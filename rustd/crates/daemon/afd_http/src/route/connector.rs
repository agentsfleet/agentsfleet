//! Third-party connector authorization flows and organization MCP servers.

use afd_auth::Scope;

use super::path::tenant_path;
use super::{Guard, NONE, RouteClass, RouteMeta, Scopes, Verb};

const CONNECTOR_READ: &[Scope] = &[Scope::ConnectorRead];
const CONNECTOR_WRITE: &[Scope] = &[Scope::ConnectorWrite];

/// Connecting an organization to something outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectorRoute {
    /// Start a connect flow for one provider.
    Connect,
    /// One provider's connection status.
    Status,
    /// Completing that flow from the dashboard, once the provider has returned
    /// the browser to it.
    Complete,
    /// Everything connectable from this organization.
    Catalog,
    /// Repositories authorized for the organization's connected GitHub App.
    GithubRepositories,
    /// Branches for one authorized GitHub repository.
    GithubRepositoryBranches,
    /// A connector's inbound event delivery.
    ///
    /// Proven by a signature over the body against this deployment's own app
    /// secret for that connector — no bearer, and no workspace in the path to
    /// read one for. Which connectors answer here is
    /// [`afd_connector::Provider::event_ingress`]'s to say; Slack is the only
    /// one today.
    Events,
    /// Organization remote HTTPS MCP server collection (`GET`, `POST`).
    McpServers,
    /// One organization remote HTTPS MCP server (`GET`, `PATCH`, `DELETE`).
    McpServer,
    /// Live handshake and tool-discovery probe for one MCP server (`POST`).
    McpServerProbe,
}

impl ConnectorRoute {
    /// Every connector route.
    pub const ALL: &'static [Self] = &[
        Self::Connect,
        Self::Status,
        Self::Complete,
        Self::Catalog,
        Self::GithubRepositories,
        Self::GithubRepositoryBranches,
        Self::Events,
        Self::McpServers,
        Self::McpServer,
        Self::McpServerProbe,
    ];

    /// The verbs this route identity serves.
    ///
    /// There is no `PUT` beside `Status`'s pair because a connection is
    /// produced by a consent round trip and cannot be asserted.
    #[must_use]
    pub const fn verbs(self) -> &'static [Verb] {
        match self {
            Self::Connect | Self::Complete | Self::McpServerProbe => &[Verb::Post],
            Self::Events | Self::McpServers => &[Verb::Get, Verb::Post],
            Self::Status => &[Verb::Get, Verb::Delete],
            Self::Catalog | Self::GithubRepositories | Self::GithubRepositoryBranches => {
                &[Verb::Get]
            }
            Self::McpServer => &[Verb::Get, Verb::Patch, Verb::Delete],
        }
    }

    /// The guard, template and scopes each route is mounted with.
    #[must_use]
    pub const fn meta(self) -> RouteMeta {
        let (guard, template, scopes) = match self {
            Self::Connect => (
                Guard::Bearer,
                tenant_path!("/connectors/{provider}/connect"),
                Scopes::Always(CONNECTOR_WRITE),
            ),
            Self::Status => (
                Guard::Bearer,
                tenant_path!("/connectors/{provider}"),
                Scopes::rw(CONNECTOR_READ, CONNECTOR_WRITE),
            ),
            Self::Catalog => (
                Guard::Bearer,
                tenant_path!("/connectors"),
                Scopes::Always(CONNECTOR_READ),
            ),
            Self::GithubRepositories => (
                Guard::Bearer,
                tenant_path!("/connectors/github/repositories"),
                Scopes::Always(CONNECTOR_READ),
            ),
            Self::GithubRepositoryBranches => (
                Guard::Bearer,
                tenant_path!("/connectors/github/repositories/{owner}/{name}/branches"),
                Scopes::Always(CONNECTOR_READ),
            ),
            Self::Complete => (
                Guard::Bearer,
                "/v1/connectors/{provider}/callback",
                Scopes::Always(CONNECTOR_WRITE),
            ),
            // `WebhookSignature` rather than `Open`, and the difference is a
            // claim rather than a layer: `plane_of` answers `None` for both,
            // because a signed delivery carries no principal to resolve. What
            // the guard records is that this route IS proven — Invariant 2
            // reads the route metadata to say nothing reaches a stream write
            // unverified, and an `Open` row here would make that read wrong
            // about the one connector route that has a wall in front of it.
            Self::Events => (
                Guard::WebhookSignature,
                "/v1/connectors/{provider}/events",
                Scopes::Always(NONE),
            ),
            Self::McpServers => (
                Guard::Bearer,
                tenant_path!("/mcp-servers"),
                Scopes::rw(CONNECTOR_READ, CONNECTOR_WRITE),
            ),
            Self::McpServer => (
                Guard::Bearer,
                tenant_path!("/mcp-servers/{server_id}"),
                Scopes::rw(CONNECTOR_READ, CONNECTOR_WRITE),
            ),
            Self::McpServerProbe => (
                Guard::Bearer,
                tenant_path!("/mcp-servers/{server_id}/probe"),
                Scopes::Always(CONNECTOR_WRITE),
            ),
        };
        let meta = RouteMeta::new(guard, RouteClass::Api, template, scopes);
        if matches!(self, Self::Status | Self::McpServer | Self::McpServerProbe) {
            meta.with_browser_cors()
        } else {
            meta
        }
    }
}
