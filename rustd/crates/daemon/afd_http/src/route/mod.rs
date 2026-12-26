//! Every shared fact about a route, in one place.
//!
//! # Why one match states every fact
//!
//! A route carries four facts: its middleware chain, the capabilities it
//! requires, its shed class and its span template. [`Route::meta`] states all
//! four at once in one exhaustive match, so a new route fails the build until
//! every one of them is chosen. Four separate switches would each need its own
//! edit, and any one that took a catch-all arm would turn a forgotten route
//! into a silent default.
//!
//! # Why the enum nests
//!
//! More than a hundred variants in one flat list is a thing nobody reads and
//! therefore nobody reviews. Grouping by family — the eleven modules beside this one — keeps
//! each file to a surface a person can hold, and rustc stays exhaustive at BOTH
//! levels: a new family and a new route within a family each fail the build
//! until matched.
//!
//! Two of those splits follow a seam worth naming. `workspace`/`fleet` divides
//! on whether a route is addressed by a fleet id; `runner`/`runner_ops` divides
//! on the GUARD — a runner speaking for itself versus a tenant operator looking
//! at runners. Each half then states its guard once instead of restating it per
//! arm.
//!
//! # Why identity carries no payload
//!
//! A route is only an identity; path parameters are the extractor's job at the
//! handler. A route that carried its parameters would make every metadata
//! match payload-shaped, and an exhaustiveness test would have to fabricate
//! values it must never read. There is nothing to fabricate, so nothing to get
//! wrong.

mod admin;
mod auth;
mod connector;
mod fleet;
mod identity;
mod mcp;
mod ops;
mod path;
mod runner;
mod runner_ops;
mod tenant;
mod verb;
mod webhook;
mod workspace;

use afd_auth::Scope;
use http::Method;

pub use self::admin::AdminRoute;
pub use self::auth::AuthRoute;
pub use self::connector::ConnectorRoute;
pub use self::fleet::FleetRoute;
pub use self::identity::Route;
pub use self::mcp::{MCP_DISCOVERY_PATH, MCP_PATH, McpRoute};
pub use self::ops::OpsRoute;
pub use self::runner::RunnerRoute;
pub use self::runner_ops::RunnerOpsRoute;
pub use self::tenant::TenantRoute;
pub use self::verb::Verb;
pub use self::webhook::WebhookRoute;
pub use self::workspace::WorkspaceRoute;

/// The six facts every route declares once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteMeta {
    /// What must be presented before a handler runs.
    pub guard: Guard,
    /// How this route behaves when the instance is over its ceiling.
    pub class: RouteClass,
    /// The low-cardinality `http.route` template. Never a concrete path: real
    /// paths carry workspace, fleet and secret identifiers, and exporting one
    /// would put tenant identity into span attributes and give the backend a
    /// distinct route value per request.
    pub template: &'static str,
    /// The capability this route requires, which may depend on the method.
    pub scopes: Scopes,
    /// Which object in the path must belong to the caller before a handler runs.
    pub ownership: Ownership,
    /// Whether the dashboard calls this tenant route directly from the browser
    /// over Cross-Origin Resource Sharing (CORS) (`AUTH-CORS`).
    pub browser_cors: bool,
}

impl RouteMeta {
    /// Builds a route's metadata. Kept terse so each route reads as one line.
    #[must_use]
    pub const fn new(
        guard: Guard,
        class: RouteClass,
        template: &'static str,
        scopes: Scopes,
    ) -> Self {
        Self {
            guard,
            class,
            template,
            scopes,
            ownership: Ownership::of(template),
            browser_cors: false,
        }
    }

    /// Marks this route as directly callable from the configured dashboard origin.
    #[must_use]
    pub const fn with_browser_cors(mut self) -> Self {
        self.browser_cors = true;
        self
    }
}

/// Which object named in the path must belong to the caller.
///
/// # Why ownership is a fact about the route
///
/// Capability and ownership are independent questions — "may you do this kind
/// of thing" and "is this particular thing yours". Left to each handler, the
/// ownership check is a call made BY HAND at the top of every workspace
/// handler; a handler that forgets it is a cross-tenant read, and nothing
/// fails, because nothing anywhere says the call should have been there.
///
/// Here it is a fact about the ROUTE, read by the router while it mounts and
/// enforced by a layer in front of every handler that needs it. A handler
/// cannot forget it, because a handler is not what performs it.
///
/// # Why it is derived from the template rather than declared
///
/// A declared field would be one more thing per route to get right, and the
/// answer is already written in the path: a route addressed by a workspace
/// spells `{workspace_id}` and one that is not does not. Deriving it means the
/// two cannot disagree — there is no second place for the fact to live.
///
/// A fleet-addressed operator route (`/v1/fleets/{fleet_id}/…`) would resolve
/// its workspace through the fleet row instead, which is a different statement
/// and a different verdict, and would add a variant here. No such route exists,
/// so declaring the variant now would be a branch nothing can reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
    /// Nothing in the path names a tenant-owned object.
    ///
    /// The tenant plane's own routes are all of this kind: `/v1/api-keys` acts
    /// on whatever the credential resolved to, so there is no identifier to
    /// check it against and the statement's own tenant predicate IS the
    /// boundary.
    None,
    /// The path's `{workspace_id}` must belong to the caller's tenant.
    Workspace,
    /// Organization-scoped connector and MCP routes under `/v1/tenants/me/*`,
    /// resolved from optional `?workspace_id` or the caller's membership with
    /// owner-only write enforcement.
    CurrentTenant,
}

/// Route prefixes that enforce organization membership + owner-only write guards.
pub const TENANT_OWNED_PREFIXES: &[&str] =
    &["/v1/tenants/me/connectors", "/v1/tenants/me/mcp-servers"];

impl Ownership {
    /// What `template` names, from the parameters and prefixes it carries.
    #[must_use]
    pub const fn of(template: &'static str) -> Self {
        if contains(template.as_bytes(), WORKSPACE_PARAMETER.as_bytes()) {
            Self::Workspace
        } else if starts_with_any(template.as_bytes(), TENANT_OWNED_PREFIXES) {
            Self::CurrentTenant
        } else {
            Self::None
        }
    }

    /// Whether a route of this kind needs an ownership layer mounted.
    #[must_use]
    pub const fn is_checked(self) -> bool {
        matches!(self, Self::Workspace | Self::CurrentTenant)
    }
}

/// Whether `haystack` begins with any prefix in `prefixes`, in a `const` context.
const fn starts_with_any(haystack: &[u8], prefixes: &[&str]) -> bool {
    match prefixes {
        [] => false,
        [prefix, rest @ ..] => {
            if starts_with(haystack, prefix.as_bytes()) {
                true
            } else {
                starts_with_any(haystack, rest)
            }
        }
    }
}

/// The path parameter a workspace-owned route is addressed by.
///
/// The macros in [`path`] spell it too, because `concat!` takes literals and a
/// `const` is not one; `the_workspace_macros_carry_the_parameter_ownership_reads`
/// is what holds the two together, since a rename that missed one would derive
/// [`Ownership::None`] for a whole family and serve it cross-tenant with
/// nothing failing (RULE UFS).
pub const WORKSPACE_PARAMETER: &str = "{workspace_id}";

/// Whether `haystack` contains `needle`, in a `const` context.
///
/// Slice patterns and recursion rather than index arithmetic, which is the same
/// device `af_core::error_code`'s spelling check uses and for the same reason:
/// every bound is proven by the pattern, so there is no comparison a reader has
/// to check and no index that could be out of range
/// (`clippy::indexing_slicing`). The depth is the template's length — sixty-odd
/// bytes — and every call site is a `const` item, so it runs while the binary
/// is built rather than while it serves.
const fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if starts_with(haystack, needle) {
        return true;
    }
    match haystack {
        [] => false,
        [_, rest @ ..] => contains(rest, needle),
    }
}

/// Whether `haystack` begins with `needle`.
const fn starts_with(haystack: &[u8], needle: &[u8]) -> bool {
    match (haystack, needle) {
        // An empty needle is a prefix of everything, which terminates the walk.
        (_, []) => true,
        ([], _) => false,
        ([head, haystack @ ..], [wanted, needle @ ..]) => {
            *head == *wanted && starts_with(haystack, needle)
        }
    }
}

/// What a request must present before its handler runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// Nothing. The route is either a probe or authenticated by its payload.
    Open,
    /// A tenant-plane credential — OIDC session/CLI token or Clerk `ak_` API key.
    Bearer,
    /// A runner-plane credential (`agt_r`). Refused for tenant callers by
    /// [`afd_auth::Plane`], which is data rather than which router mounted it.
    RunnerBearer,
    /// An access token a person granted an AI app for the MCP server. Refused
    /// on every other plane, and answered with where to sign in.
    McpBearer,
    /// An HMAC over the request body, keyed per fleet.
    WebhookHmac,
    /// The per-fleet webhook signature header.
    WebhookSignature,
    /// A delivery the handler verifies by its payload signature, because the
    /// secret it needs is looked up per provider or per deployment and the
    /// layer cannot hold it. The layer classifies no plane, exactly as for
    /// `Open`; the difference is published: such a route can answer 401.
    PayloadSigned,
}

/// What happens to a request when the instance is at its ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteClass {
    /// Never shed. If an instance is too loaded to answer `/readyz`, the
    /// answer an orchestrator needs is the one it cannot get.
    Ops,
    /// Long-lived Server-Sent Events, capped separately: one stream holds a
    /// connection for minutes, so counting it against the request ceiling
    /// would let a handful of dashboards close the API.
    Stream,
    /// An ordinary request, subject to the in-flight ceiling.
    Api,
}

/// The capability a route requires, which some routes vary by method.
///
/// `HEAD` is deliberately absent. agentsfleetd does not serve it, so the
/// router refuses it rather than letting a method with no rung here fall
/// through to a write scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scopes {
    /// The same requirement whatever the method.
    Always(&'static [Scope]),
    /// Per-method rungs. Anything unnamed takes `otherwise`, which is always
    /// the more privileged of the pair: a method nobody thought about can only
    /// ever be refused too often, never too rarely.
    ByMethod {
        /// What a `GET` requires, when reads are cheaper than writes.
        get: Option<&'static [Scope]>,
        /// What a `DELETE` requires, when destruction outranks mutation.
        delete: Option<&'static [Scope]>,
        /// Everything else.
        otherwise: &'static [Scope],
    },
}

/// The empty requirement: authenticated, but no capability.
pub const NONE: &[Scope] = &[];

impl Scopes {
    /// A read rung and a write rung.
    #[must_use]
    pub const fn rw(read: &'static [Scope], write: &'static [Scope]) -> Self {
        Self::ByMethod {
            get: Some(read),
            delete: None,
            otherwise: write,
        }
    }

    /// Read, write, and a destructive rung above both.
    #[must_use]
    pub const fn rwa(
        read: &'static [Scope],
        write: &'static [Scope],
        admin: &'static [Scope],
    ) -> Self {
        Self::ByMethod {
            get: Some(read),
            delete: Some(admin),
            otherwise: write,
        }
    }

    /// A write rung with a destructive rung above it, and no cheaper read.
    #[must_use]
    pub const fn wa(write: &'static [Scope], admin: &'static [Scope]) -> Self {
        Self::ByMethod {
            get: None,
            delete: Some(admin),
            otherwise: write,
        }
    }

    /// The scopes `method` requires on this route.
    ///
    /// Any one of them satisfies it. The requirement is the MINIMAL scope and
    /// relies on the parse-time hierarchy closure, so a `fleet:admin` holder
    /// passes a `fleet:read` gate and the refusal names the least scope that
    /// would unblock the caller.
    #[must_use]
    pub fn required(self, method: &Method) -> &'static [Scope] {
        match self {
            Self::Always(scopes) => scopes,
            Self::ByMethod {
                get,
                delete,
                otherwise,
            } => match *method {
                Method::GET => get.unwrap_or(otherwise),
                Method::DELETE => delete.unwrap_or(otherwise),
                _ => otherwise,
            },
        }
    }
}
